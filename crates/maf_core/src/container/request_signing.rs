//! Signing of outgoing HTTP requests made by room containers.
//!
//! Every request a guest makes carries an `X-Maf-Id` header that lets the receiver check which room
//! sent it, without the room's secret ever leaving the host:
//!
//! ```text
//! X-Maf-Id: v1:<room id>:<unix timestamp>:<signature>
//! signature = base64url_nopad(HMAC-SHA256(room secret, "v1\n<room id>\n<timestamp>\n<METHOD>\n<path and query>"))
//! ```
//!
//! The signature covers the method, path and timestamp, so a captured header cannot be reused for
//! another endpoint, and receivers should reject stale timestamps (`@usemaf/platform`'s
//! `verifyMafRequest` allows 5 minutes by default). The previous format sent the raw secret
//! (`room:<id>:<secret>`) to every host a guest called.

use base64::Engine;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use uuid::Uuid;

/// Name of the header carrying the signature.
pub const HEADER_NAME: &str = "X-Maf-Id";

const VERSION: &str = "v1";

/// Builds the `X-Maf-Id` header value for a request from room `room_id`.
pub fn sign_request(
    room_id: Uuid,
    secret: &str,
    timestamp: u64,
    method: &http::Method,
    path_and_query: &str,
) -> String {
    let message = format!("{VERSION}\n{room_id}\n{timestamp}\n{method}\n{path_and_query}");

    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts keys of any length");
    mac.update(message.as_bytes());
    let signature =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());

    format!("{VERSION}:{room_id}:{timestamp}:{signature}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM_ID: Uuid = Uuid::from_u128(0x1234_5678_9abc_def0_1234_5678_9abc_def0);

    #[test]
    fn header_does_not_contain_the_secret() {
        let secret = "super-secret-room-key";
        let header = sign_request(ROOM_ID, secret, 1_700_000_000, &http::Method::GET, "/a?b=c");

        assert!(!header.contains(secret));
        assert!(header.starts_with(&format!("v1:{ROOM_ID}:1700000000:")));
    }

    #[test]
    fn signature_matches_known_vector() {
        // Shared with the TypeScript verifier's expectations: changing it is a wire-format change.
        let header = sign_request(
            ROOM_ID,
            "secret",
            1_700_000_000,
            &http::Method::POST,
            "/hook",
        );
        assert_eq!(
            header,
            "v1:12345678-9abc-def0-1234-56789abcdef0:1700000000:\
             wexoBCx8PCWzVQJZ9N6sHxc0Dim19jCYaU31aJg1gdo"
        );
    }

    #[test]
    fn signature_depends_on_method_and_path() {
        let sign = |method, path| sign_request(ROOM_ID, "secret", 1, &method, path);

        let base = sign(http::Method::GET, "/a");
        assert_ne!(base, sign(http::Method::POST, "/a"));
        assert_ne!(base, sign(http::Method::GET, "/b"));
    }
}
