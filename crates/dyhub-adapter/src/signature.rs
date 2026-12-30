use hmac::{Hmac, Mac};
use http::HeaderMap;
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

const SIGNATURE_HEADER: &str = "x-dyhub-signature";
const SIGNATURE_PREFIX: &str = "sha256=";
const SIGNATURE_HEX_LEN: usize = 64;

pub fn hmac_sha256_hex(raw_body: &[u8], secret: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .expect("HMAC-SHA256 accepts keys of any length");
    mac.update(raw_body);
    hex::encode(mac.finalize().into_bytes())
}

/// Verifies `X-DyHub-Signature: sha256=<64 hex chars>` over the original bytes.
///
/// An empty secret intentionally disables verification, matching the legacy
/// server's `if (!secret) return true` behavior. Prefix and hex digits are
/// ASCII-case-insensitive; whitespace, short/long digests and malformed values
/// are rejected.
pub fn verify_signature(raw_body: &[u8], headers: &HeaderMap, secret: &str) -> bool {
    if secret.is_empty() {
        return true;
    }
    let Some(value) = headers.get(SIGNATURE_HEADER) else {
        return false;
    };
    let Ok(signature) = value.to_str() else {
        return false;
    };
    let Some((prefix, digest)) = signature.split_at_checked(SIGNATURE_PREFIX.len()) else {
        return false;
    };
    if !prefix.eq_ignore_ascii_case(SIGNATURE_PREFIX)
        || digest.len() != SIGNATURE_HEX_LEN
        || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return false;
    }
    let Ok(decoded) = hex::decode(digest) else {
        return false;
    };
    if decoded.len() != 32 {
        return false;
    }

    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .expect("HMAC-SHA256 accepts keys of any length");
    mac.update(raw_body);
    mac.verify_slice(&decoded).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers_with(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(SIGNATURE_HEADER, value.parse().expect("valid header value"));
        headers
    }

    #[test]
    fn known_hmac_vector_matches_node_crypto() {
        let raw = b"The quick brown fox jumps over the lazy dog";
        let expected = "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8";
        assert_eq!(hmac_sha256_hex(raw, "key"), expected);
        assert!(verify_signature(
            raw,
            &headers_with(&format!("sha256={expected}")),
            "key"
        ));
    }

    #[test]
    fn prefix_and_hex_case_are_ignored_but_payload_bytes_are_exact() {
        let raw = br#"{"type":"chat","data":{"content":"x"}}"#;
        let digest = hmac_sha256_hex(raw, "s3cret");
        let upper = digest.to_ascii_uppercase();

        assert!(verify_signature(
            raw,
            &headers_with(&format!("sha256={upper}")),
            "s3cret"
        ));
        assert!(verify_signature(
            raw,
            &headers_with(&format!("SHA256={digest}")),
            "s3cret"
        ));
        assert!(verify_signature(
            raw,
            &headers_with(&format!("ShA256={upper}")),
            "s3cret"
        ));
        assert!(!verify_signature(
            b"{\"type\":\"chat\"}",
            &headers_with(&format!("sha256={digest}")),
            "s3cret"
        ));
        assert!(verify_signature(raw, &headers_with("garbage"), ""));
        assert!(verify_signature(raw, &HeaderMap::new(), ""));
        assert!(!verify_signature(raw, &HeaderMap::new(), "s3cret"));
    }

    #[test]
    fn malformed_digests_are_rejected() {
        let raw = b"payload";
        let digest = hmac_sha256_hex(raw, "key");
        let cases = [
            String::new(),
            digest.clone(),
            format!("sha1={digest}"),
            format!("sha256= {digest}"),
            format!("sha256={digest} "),
            format!("sha256={}", &digest[..63]),
            format!("sha256={digest}0"),
            format!("sha256={}", "z".repeat(64)),
            "sha256=".to_string(),
        ];
        for value in cases {
            assert!(
                !verify_signature(raw, &headers_with(&value), "key"),
                "malformed signature should fail: {value}"
            );
        }
    }

    #[test]
    fn wrong_secret_fails() {
        let raw = b"payload";
        let digest = hmac_sha256_hex(raw, "correct");
        assert!(!verify_signature(
            raw,
            &headers_with(&format!("sha256={digest}")),
            "wrong"
        ));
    }
}
