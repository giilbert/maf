/**
 * Name of the header MAF attaches to every outgoing HTTP request made by a
 * room.
 */
export const MAF_REQUEST_HEADER = "x-maf-id";

const VERSION = "v1";
const DEFAULT_MAX_AGE_SECONDS = 5 * 60;

export class MafRequestVerificationError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "MafRequestVerificationError";
  }
}

export interface VerifyMafRequestOptions {
  /** Value of the `X-Maf-Id` header. */
  header: string | null | undefined;
  /** The request's HTTP method, e.g. `"POST"`. */
  method: string;
  /**
   * The request URL, or just its path and query (`/hook?x=1`). Only the path
   * and query are checked, so this works behind proxies that change the host,
   * but not ones that rewrite the path.
   */
  url: string | URL;
  /**
   * Returns the secret of the room that claims to have sent the request, for
   * example `(id) => client.room({ id }).then((room) => room.secret)`.
   */
  getSecret: (roomId: string) => string | Promise<string>;
  /** How old a signature may be. Defaults to 5 minutes. */
  maxAgeSeconds?: number;
  /** Current time in seconds since the epoch. Defaults to `Date.now()`. */
  now?: number;
}

/**
 * Verifies that an incoming HTTP request was made by a MAF room, using the
 * signed `X-Maf-Id` header MAF attaches to room requests.
 *
 * The header is `v1:<room id>:<timestamp>:<signature>`, where the signature is
 * an HMAC-SHA256 (keyed by the room's secret) over the version, room ID,
 * timestamp, method and path. The room secret itself is never sent.
 *
 * @example
 * const { roomId } = await verifyMafRequest({
 *   header: req.headers.get("x-maf-id"),
 *   method: req.method,
 *   url: req.url,
 *   getSecret: async (id) => (await client.room({ id })).secret,
 * });
 *
 * @returns The ID of the room that sent the request.
 * @throws {MafRequestVerificationError} If the header is missing, malformed,
 * expired or has an invalid signature.
 */
export async function verifyMafRequest(
  options: VerifyMafRequestOptions,
): Promise<{ roomId: string }> {
  const { header } = options;
  if (!header) throw new MafRequestVerificationError("missing X-Maf-Id header");

  const parts = header.split(":");
  if (parts.length !== 4 || parts[0] !== VERSION)
    throw new MafRequestVerificationError("malformed X-Maf-Id header");

  const [, roomId, timestampText, signature] = parts;

  const timestamp = Number(timestampText);
  if (!/^\d+$/.test(timestampText) || !Number.isSafeInteger(timestamp))
    throw new MafRequestVerificationError("malformed X-Maf-Id timestamp");

  const now = options.now ?? Math.floor(Date.now() / 1000);
  const maxAge = options.maxAgeSeconds ?? DEFAULT_MAX_AGE_SECONDS;
  if (Math.abs(now - timestamp) > maxAge)
    throw new MafRequestVerificationError("X-Maf-Id signature has expired");

  const url =
    typeof options.url === "string"
      ? new URL(options.url, "http://localhost")
      : options.url;

  const message = [
    VERSION,
    roomId,
    timestampText,
    options.method.toUpperCase(),
    url.pathname + url.search,
  ].join("\n");

  const encoder = new TextEncoder();
  const key = await crypto.subtle.importKey(
    "raw",
    encoder.encode(await options.getSecret(roomId)),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["verify"],
  );

  const valid = await crypto.subtle.verify(
    "HMAC",
    key,
    decodeBase64Url(signature),
    encoder.encode(message),
  );
  if (!valid)
    throw new MafRequestVerificationError("invalid X-Maf-Id signature");

  return { roomId };
}

function decodeBase64Url(value: string): Uint8Array<ArrayBuffer> {
  if (!/^[A-Za-z0-9_-]*$/.test(value))
    throw new MafRequestVerificationError("malformed X-Maf-Id signature");

  const base64 = value.replace(/-/g, "+").replace(/_/g, "/");
  const binary = atob(base64 + "=".repeat((4 - (base64.length % 4)) % 4));

  return Uint8Array.from(binary, (c) => c.charCodeAt(0));
}
