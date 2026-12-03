import Emittery from "emittery";
import { Channel } from "./channel";
import { Store, StoreOptions } from "./store";
import { RxPacket, TxPacket } from "./packet";
import type { TypedMafClient } from "./typed";

export interface MafClientOptions {
  server: MafServerOptions;
}

/**
 * Options for connecting to a MAF server.
 *
 * This will be in the form of either:
 * - `{ type: "dev" }` or `"dev"` (as a string literal) to connect to the
 * default development server at `http://localhost:1147`.
 * - `{ type: "dev", url: URL | string }` to connect to a development server
 * hosted at a custom URL.
 * - `{ type: "platform", url: URL | string, app: string }` to connect to MAF
 * Platform at the specified URL for the specified app.
 * - `"custom"` to connect to a custom server. The `url` given should be a URL
 * to a room's connection endpoint. The route layout and configuration of rooms
 * is up to the server implementation and is not standardized by MAF.
 */
export type MafServerOptions =
  | { type: "dev"; url?: string | URL }
  | {
      type: "platform";
      url: string | URL;
      app: string;
    }
  | { type: "custom"; url: string | URL }
  | "dev";

export const DEFAULT_DEV_SERVER_URL = "http://localhost:1147";

/**
 * Events emitted by the {@link MafClient}
 *
 * @see MafClient
 */
export interface MafClientEvents {
  ready: SessionInfo;
  close: void;
}

export interface SessionInfo {
  id: string;
}

export type ConnectRoomOptions =
  | { type: "default" }
  | {
      type: "room";
      id: string;
    };

export type ConnectOptions = ConnectRoomOptions & {
  auth?:
    | {
        type: "token";
        token: string;
      }
    | {
        type: "anonymous";
        data?: Record<string, unknown>;
      };
};

export class MafUntypedBaseClient extends Emittery<MafClientEvents> {
  public readonly url: URL;

  private _sessionInfo?: SessionInfo;
  private _ws?: WebSocket;

  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  private _channels: Record<string, Channel<any>> = {};
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  private _stores: Record<string, Store<any>> = {};
  private _storeData: Record<string, unknown> = {};

  private _rpcId = 0;
  private _rpcCalls: Map<number, (data: unknown) => void> = new Map();

  private _cleanups: (() => void)[] = [];

  public get ws() {
    if (!this._ws) throw new Error("WebSocket is not connected");
    return this._ws;
  }

  public get sessionInfo() {
    if (!this._sessionInfo) throw new Error("Session info is not available");
    return this._sessionInfo;
  }

  constructor(options: MafClientOptions) {
    super();

    let url: URL;

    if (options.server === "dev") {
      url = new URL(DEFAULT_DEV_SERVER_URL);
      // In dev mode, use _/_ as the app for parity with the Platform server
      url.pathname = "@/_/_";
    } else if (options.server.type === "dev") {
      url = new URL(options.server.url || DEFAULT_DEV_SERVER_URL);
      url.pathname = "@/_/_";
    } else if (options.server.type === "platform") {
      url = new URL(options.server.url);
      url.pathname = `@/${options.server.app}`;
    } else if (options.server.type === "custom") {
      url = new URL(options.server.url);
    } else {
      throw new Error("Invalid server options");
    }

    this.url = url;
  }

  async connect(options: ConnectOptions = { type: "default" }) {
    const connectionUrl = new URL(this.url);
    if (options.type === "room") {
      // If the connection type is "room" (authenticated api request, etc.), add
      // the room ID to the path
      connectionUrl.pathname += `/${options.id}/connect`;
    } else if (options.type === "default") {
      // If the connection type is "default" (auto created room), use "default"
      connectionUrl.pathname += "/default/connect";
    } else {
      throw new Error("Invalid connection options");
    }

    if (options.auth) {
      if (options.auth.type === "token") {
        connectionUrl.searchParams.set("token", options.auth.token);
      } else if (options.auth.type === "anonymous") {
        connectionUrl.searchParams.set(
          "auth",
          btoa(JSON.stringify(options.auth.data || {})),
        );
      } else {
        throw new Error("Invalid auth options");
      }
    }

    const ws = new WebSocket(connectionUrl);
    this._ws = ws;

    await new Promise((resolve, reject) => {
      ws.addEventListener("open", resolve, { once: true });
      ws.addEventListener("error", reject, { once: true });
    });

    ws.send(
      JSON.stringify({
        type: "Handshake",
        data: {
          auth: {
            username: "hello",
            session: "12345",
          },
        },
      }),
    );

    const handshakeResponse = await new Promise<SessionInfo>(
      (resolve, reject) => {
        ws.addEventListener(
          "message",
          (event) => {
            const { data, type } = JSON.parse(event.data);
            if (type === "Handshake") resolve(data);
          },
          { once: true },
        );

        ws.addEventListener("error", reject, { once: true });
      },
    );

    this._sessionInfo = handshakeResponse;
    this.emit("ready", handshakeResponse);

    const handleMessage = (event: MessageEvent) => {
      if (typeof event.data === "string") {
        this.handleMessage(JSON.parse(event.data));
      } else {
        console.warn("Received non-string message:", event.data);
      }
    };
    ws.addEventListener("message", handleMessage);

    this._cleanups.push(() => {
      ws.removeEventListener("message", handleMessage);
    });

    ws.addEventListener(
      "close",
      () => {
        ws.removeEventListener("message", handleMessage);
        this.emit("close", undefined);
      },
      { once: true },
    );

    return handshakeResponse;
  }

  public disconnect() {
    if (this._ws) {
      if (this._ws.readyState === WebSocket.OPEN) {
        this._ws.close();
        for (const cleanup of this._cleanups) cleanup();
      } else if (this._ws.readyState === WebSocket.CONNECTING) {
        const wsRef = this._ws;
        this._ws.onopen = () => {
          wsRef.close();
          for (const cleanup of this._cleanups) cleanup();
        };
      }

      this._ws = undefined;
      this._sessionInfo = undefined;
    }
  }

  private async handleMessage(packet: RxPacket) {
    if (packet.type === "ChannelSend") {
      const { channel, data } = packet.data;
      this._channels[channel]?.emit("message", data);
    } else if (packet.type === "TypedRpcResponse") {
      const { id, result } = packet.data;
      this._rpcCalls.get(id)?.(result);
      this._rpcCalls.delete(id);
    } else if (packet.type === "ManyStoreUpdate") {
      for (const { store, data } of packet.data) {
        this._storeData[store] = data;
        this._stores[store]?.emit("change", data);
      }
    } else if (packet.type === "StoreUpdate") {
      const { store, data } = packet.data;
      this._storeData[store] = data;
      this._stores[store]?.emit("change", data);
    }
  }

  public channel<T>(name: string) {
    if (!this._channels[name])
      this._channels[name] = new Channel<T>(this, name);
    return this._channels[name];
  }

  public send(message: TxPacket) {
    this.ws.send(JSON.stringify(message));
  }

  public untypedRpc<T>(method: string, ...params: unknown[]) {
    const id = this._rpcId++;

    this.send({
      type: "TypedRpcCall",
      data: {
        method,
        id,
        params: params.length === 1 ? params[0] : params,
      },
    });

    return new Promise<T>((resolve, reject) => {
      // Arbitrary limit to prevent out-of-memory errors
      const MAX_RPC_CALLS = 5_000;

      if (this._rpcCalls.size > MAX_RPC_CALLS) {
        reject(
          new Error(`Maximum number of RPC calls exceeded (${MAX_RPC_CALLS})`),
        );
        return;
      }

      // TODO: handle timeout
      this._rpcCalls.set(id, (data) => {
        if (data instanceof Error) {
          reject(data);
        } else {
          resolve(data as T);
        }
      });
    });
  }

  public untypedStore<T>(name: string, options?: StoreOptions<T>) {
    const data = this._storeData[name];
    if (!this._stores[name])
      this._stores[name] = new Store(this, name, {
        default: data as T,
        ...options,
      });
    return this._stores[name] as Store<T>;
  }
}

/**
 * A MAF client for connecting to a MAF server.
 *
 * This is an untyped client, meaning that MAF types (stores and RPCs) are not
 * known and must be specified manually.
 *
 * @see TypedMafClient
 */
export class MafClient extends MafUntypedBaseClient {
  constructor(options: MafClientOptions) {
    super(options);
  }

  /**
   * Get a store by name.
   *
   * @param name The name of the store as defined on the server. Check the
   * server-side guide for how to define stores.
   * @param options Options for the store.
   * @returns The store instance.
   *
   * @see https://maf.gilbertz.me/docs/build/store
   */
  public store<T>(name: string, options?: StoreOptions<T>): Store<T> {
    return this.untypedStore(name, options) as Store<T>;
  }

  /**
   * Invoke an RPC method by name. The parameters and return type should be
   * serializable data.
   *
   * @param method The name of the RPC method to invoke.
   * @param params Any number of parameters to invoke the RPC method with.
   * @returns The return value of the RPC, serialized from the server.
   *
   * @see https://maf.gilbertz.me/docs/build/rpc
   */
  public rpc<T>(method: string, ...params: unknown[]) {
    return this.untypedRpc<T>(method, ...params);
  }
}
