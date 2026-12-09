use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use rsa::PrivateKey;
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::sha2::Sha256 as RsaSha256;
use serde_json::json;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq as _;

use super::ForgeError;

const SHA256_BLOCK_SIZE: usize = 64;

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut padded = [0u8; SHA256_BLOCK_SIZE];
    if key.len() > SHA256_BLOCK_SIZE {
        let hashed = Sha256::digest(key);
        padded[..32].copy_from_slice(&hashed);
    } else {
        padded[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; SHA256_BLOCK_SIZE];
    let mut opad = [0x5cu8; SHA256_BLOCK_SIZE];
    for i in 0..SHA256_BLOCK_SIZE {
        ipad[i] ^= padded[i];
        opad[i] ^= padded[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

pub fn verify_hmac_sha256_hex(
    secret: &str,
    payload: &[u8],
    provided: &str,
    require_prefix: bool,
) -> bool {
    if secret.is_empty() {
        return false;
    }
    let hex = match provided.trim().strip_prefix("sha256=") {
        Some(rest) => rest,
        None if !require_prefix => provided.trim(),
        None => return false,
    };
    let Some(actual) = decode_hex_32(hex) else {
        return false;
    };
    let expected = hmac_sha256(secret.as_bytes(), payload);
    bool::from(expected.ct_eq(&actual))
}

pub fn verify_shared_secret(expected: &str, provided: &str) -> bool {
    if expected.is_empty() || provided.is_empty() {
        return false;
    }
    let a = Sha256::digest(expected.as_bytes());
    let b = Sha256::digest(provided.as_bytes());
    bool::from(a.as_slice().ct_eq(b.as_slice()))
}

pub fn sign_github_app_jwt(
    app_id: &str,
    private_key_pem: &str,
    now: Timestamp,
) -> Result<String, ForgeError> {
    if app_id.trim().is_empty() {
        return Err(ForgeError::InvalidKey(
            "GitHub App id cannot be empty".into(),
        ));
    }
    let pem = private_key_pem.trim();
    let key = PrivateKey::from_pkcs8_pem(pem)
        .or_else(|_| PrivateKey::from_pkcs1_pem(pem))
        .map_err(|error| ForgeError::InvalidKey(error.to_string()))?;

    let iat = now.as_second().saturating_sub(60);
    let exp = now.as_second().saturating_add(540);
    let header = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&json!({
            "alg": "RS256",
            "typ": "JWT",
        }))
        .map_err(|e| ForgeError::InvalidKey(e.to_string()))?,
    );
    let claims = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&json!({
            "iat": iat,
            "exp": exp,
            "iss": app_id.trim(),
        }))
        .map_err(|e| ForgeError::InvalidKey(e.to_string()))?,
    );
    let signing_input = format!("{header}.{claims}");
    let sig = key
        .pkcs1v15_sign::<RsaSha256>(signing_input.as_bytes())
        .map_err(|error| ForgeError::InvalidKey(error.to_string()))?;
    Ok(format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(&sig)))
}

fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, &[hi_b, lo_b]) in bytes.as_chunks::<2>().0.iter().enumerate() {
        let hi = hex_nibble(hi_b)?;
        let lo = hex_nibble(lo_b)?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use jiff::Timestamp;
    use rsa::pkcs1::EncodeRsaPrivateKey;
    use rsa::pkcs8::EncodePrivateKey;
    use rsa::pkcs8::LineEnding;
    use rsa::sha2::Sha256 as RsaSha256;

    use super::*;
    use crate::auth::hex_lower;
    use crate::auth::jwt::test_support::rsa_private_key;

    #[test]
    fn hmac_sha256_matches_rfc_4231_and_verifies_signatures() {
        let key = b"Jefe";
        let data = b"what do ya want for nothing?";
        assert_eq!(
            hex_lower(&hmac_sha256(key, data)),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );

        let long_key = vec![0xaa; 131];
        let long_data = b"Test Using Larger Than Block-Size Key - Hash Key First";
        assert_eq!(
            hex_lower(&hmac_sha256(&long_key, long_data)),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );

        let prefixed = format!(
            "sha256={}",
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert!(verify_hmac_sha256_hex("Jefe", data, &prefixed, true));
        assert!(verify_hmac_sha256_hex(
            "Jefe",
            data,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
            false
        ));
        assert!(!verify_hmac_sha256_hex(
            "Jefe",
            data,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
            true
        ));
        assert!(!verify_hmac_sha256_hex(
            "Jefe",
            b"tampered",
            &prefixed,
            true
        ));
        assert!(!verify_hmac_sha256_hex("", data, &prefixed, true));
    }

    #[test]
    fn shared_secret_check_uses_exact_match_and_rejects_empty() {
        assert!(verify_shared_secret("gl-secret-1", "gl-secret-1"));
        assert!(!verify_shared_secret("gl-secret-1", "gl-secret-2"));
        assert!(!verify_shared_secret("gl-secret-1", "gl-secret-10"));
        assert!(!verify_shared_secret("", "a"));
        assert!(!verify_shared_secret("a", ""));
    }

    #[test]
    fn github_app_jwt_signs_with_pkcs1_and_pkcs8_pem_keys() {
        let key = rsa_private_key();
        let pub_key = key.to_public_key();
        let now = Timestamp::from_second(1_700_000_000).unwrap();

        let pkcs1 = key.to_pkcs1_pem(LineEnding::LF).unwrap();
        let pkcs8 = key.to_pkcs8_pem(LineEnding::LF).unwrap();

        for pem in [pkcs1.as_str(), pkcs8.as_str()] {
            let jwt = sign_github_app_jwt("123456", pem, now).expect("jwt signed");
            let parts: Vec<&str> = jwt.split('.').collect();
            assert_eq!(parts.len(), 3);
            let signing_input = format!("{}.{}", parts[0], parts[1]);
            let sig = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
            pub_key
                .pkcs1v15_verify::<RsaSha256>(signing_input.as_bytes(), &sig)
                .expect("rsa verify");
            let claims: serde_json::Value =
                serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
            assert_eq!(claims["iss"], "123456");
            assert_eq!(claims["iat"], 1_699_999_940);
            assert_eq!(claims["exp"], 1_700_000_540);
        }
    }
}
