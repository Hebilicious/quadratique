use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use p256::ecdsa::{Signature as P256Signature, VerifyingKey as P256VerifyingKey};
use rsa::BoxedUint;
use rsa::sha2::Sha256;
use serde::Deserialize;
use signature::Verifier as _;

use super::non_empty_trimmed;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JwtError {
    InvalidFormat,
    UnsupportedAlgorithm(String),
    KeyNotFound,
    InvalidKey,
    InvalidSignature,
    InvalidClaims,
    Expired,
    NotYetValid,
    InvalidIssuer,
    InvalidAudience,
    MissingIdentity,
}

impl fmt::Display for JwtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JwtError::InvalidFormat => f.write_str("malformed JWT"),
            JwtError::UnsupportedAlgorithm(alg) => {
                write!(f, "unsupported JWT algorithm {alg:?}")
            }
            JwtError::KeyNotFound => f.write_str("no matching signing key in JWKS"),
            JwtError::InvalidKey => f.write_str("invalid JWK parameters"),
            JwtError::InvalidSignature => f.write_str("invalid JWT signature"),
            JwtError::InvalidClaims => f.write_str("invalid JWT claims"),
            JwtError::Expired => f.write_str("JWT has expired"),
            JwtError::NotYetValid => f.write_str("JWT is not yet valid"),
            JwtError::InvalidIssuer => f.write_str("unexpected JWT issuer"),
            JwtError::InvalidAudience => f.write_str("unexpected JWT audience"),
            JwtError::MissingIdentity => {
                f.write_str("JWT carries neither email nor service token common_name")
            }
        }
    }
}

impl std::error::Error for JwtError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CfAccessIdentity {
    User {
        email: String,
        subject: Option<String>,
        display_name: Option<String>,
    },
    ServiceToken {
        common_name: String,
        subject: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedCfAccessJwt {
    pub identity: CfAccessIdentity,
    pub issuer: String,
    pub audience: Vec<String>,
    pub expires_at: i64,
}

#[derive(Deserialize)]
struct JwtHeader {
    alg: String,
    kid: Option<String>,
}

#[derive(Deserialize)]
struct Jwks {
    keys: Vec<Jwk>,
}

#[derive(Deserialize)]
struct Jwk {
    kty: String,
    kid: Option<String>,
    alg: Option<String>,
    #[serde(rename = "use")]
    use_field: Option<String>,
    n: Option<String>,
    e: Option<String>,
    crv: Option<String>,
    x: Option<String>,
    y: Option<String>,
}

#[derive(Deserialize)]
struct RawCfAccessClaims {
    iss: Option<String>,
    aud: Option<AudienceClaim>,
    exp: Option<i64>,
    nbf: Option<i64>,
    sub: Option<String>,
    email: Option<String>,
    common_name: Option<String>,
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum AudienceClaim {
    One(String),
    Many(Vec<String>),
}

impl AudienceClaim {
    fn into_vec(self) -> Vec<String> {
        match self {
            AudienceClaim::One(value) => vec![value],
            AudienceClaim::Many(values) => values,
        }
    }
}

const NOT_BEFORE_CLOCK_SKEW_SECS: i64 = 60;

pub fn verify_cf_access_jwt(
    token: &str,
    jwks_json: &str,
    expected_issuer: &str,
    expected_audience: &str,
    now: Timestamp,
) -> Result<VerifiedCfAccessJwt, JwtError> {
    let mut parts = token.split('.');
    let header_b64 = parts.next().ok_or(JwtError::InvalidFormat)?;
    let claims_b64 = parts.next().ok_or(JwtError::InvalidFormat)?;
    let sig_b64 = parts.next().ok_or(JwtError::InvalidFormat)?;
    if parts.next().is_some()
        || header_b64.is_empty()
        || claims_b64.is_empty()
        || sig_b64.is_empty()
    {
        return Err(JwtError::InvalidFormat);
    }

    let header_bytes = URL_SAFE_NO_PAD
        .decode(header_b64)
        .map_err(|_| JwtError::InvalidFormat)?;
    let header: JwtHeader =
        serde_json::from_slice(&header_bytes).map_err(|_| JwtError::InvalidFormat)?;
    if header.alg != "RS256" && header.alg != "ES256" {
        return Err(JwtError::UnsupportedAlgorithm(header.alg));
    }

    let sig_bytes = URL_SAFE_NO_PAD
        .decode(sig_b64)
        .map_err(|_| JwtError::InvalidSignature)?;
    let jwks: Jwks = serde_json::from_str(jwks_json).map_err(|_| JwtError::InvalidKey)?;
    let expected_kty = match header.alg.as_str() {
        "RS256" => "RSA",
        "ES256" => "EC",
        _ => return Err(JwtError::UnsupportedAlgorithm(header.alg)),
    };
    let signing_input = &token[..header_b64.len() + 1 + claims_b64.len()];

    let candidates: Vec<&Jwk> = jwks
        .keys
        .iter()
        .filter(|jwk| jwk.kty == expected_kty)
        .filter(|jwk| jwk.use_field.as_deref().is_none_or(|u| u == "sig"))
        .filter(|jwk| jwk.alg.as_deref().is_none_or(|a| a == header.alg))
        .filter(|jwk| {
            header
                .kid
                .as_deref()
                .is_none_or(|kid| jwk.kid.as_deref() == Some(kid))
        })
        .collect();
    if candidates.is_empty() {
        return Err(JwtError::KeyNotFound);
    }

    let mut verified = false;
    let mut saw_valid_key = false;
    for jwk in candidates {
        match header.alg.as_str() {
            "RS256" => {
                if let Ok(key) = rsa_key_from_jwk(jwk) {
                    saw_valid_key = true;
                    if key
                        .pkcs1v15_verify::<Sha256>(signing_input.as_bytes(), &sig_bytes)
                        .is_ok()
                    {
                        verified = true;
                        break;
                    }
                }
            }
            "ES256" => {
                if let Ok(key) = p256_key_from_jwk(jwk) {
                    saw_valid_key = true;
                    if let Ok(signature) = P256Signature::from_slice(&sig_bytes)
                        && key.verify(signing_input.as_bytes(), &signature).is_ok()
                    {
                        verified = true;
                        break;
                    }
                }
            }
            _ => unreachable!(),
        }
    }
    if !saw_valid_key {
        return Err(JwtError::InvalidKey);
    }
    if !verified {
        return Err(JwtError::InvalidSignature);
    }

    let claims_bytes = URL_SAFE_NO_PAD
        .decode(claims_b64)
        .map_err(|_| JwtError::InvalidClaims)?;
    let claims: RawCfAccessClaims =
        serde_json::from_slice(&claims_bytes).map_err(|_| JwtError::InvalidClaims)?;

    let issuer = claims.iss.ok_or(JwtError::InvalidIssuer)?;
    if normalize_issuer(&issuer) != normalize_issuer(expected_issuer) || issuer.is_empty() {
        return Err(JwtError::InvalidIssuer);
    }

    let audience = claims.aud.ok_or(JwtError::InvalidAudience)?.into_vec();
    if !audience.iter().any(|entry| entry == expected_audience) {
        return Err(JwtError::InvalidAudience);
    }

    let exp = claims.exp.ok_or(JwtError::InvalidClaims)?;
    let now_secs = now.as_second();
    if now_secs >= exp {
        return Err(JwtError::Expired);
    }
    if let Some(nbf) = claims.nbf
        && now_secs.saturating_add(NOT_BEFORE_CLOCK_SKEW_SECS) < nbf
    {
        return Err(JwtError::NotYetValid);
    }

    let subject = non_empty_trimmed(claims.sub.as_deref());
    let common_name = non_empty_trimmed(claims.common_name.as_deref());
    let email = non_empty_trimmed(claims.email.as_deref());
    let display_name = non_empty_trimmed(claims.name.as_deref());

    let identity = if let Some(common_name) = common_name {
        CfAccessIdentity::ServiceToken {
            common_name,
            subject,
        }
    } else if let Some(email) = email {
        CfAccessIdentity::User {
            email,
            subject,
            display_name,
        }
    } else {
        return Err(JwtError::MissingIdentity);
    };

    Ok(VerifiedCfAccessJwt {
        identity,
        issuer,
        audience,
        expires_at: exp,
    })
}

fn normalize_issuer(issuer: &str) -> &str {
    issuer.trim().trim_end_matches('/')
}

fn rsa_key_from_jwk(jwk: &Jwk) -> Result<rsa::PublicKey, JwtError> {
    let n_b64 = jwk.n.as_deref().ok_or(JwtError::InvalidKey)?;
    let e_b64 = jwk.e.as_deref().ok_or(JwtError::InvalidKey)?;
    let n_bytes = URL_SAFE_NO_PAD
        .decode(n_b64)
        .map_err(|_| JwtError::InvalidKey)?;
    let e_bytes = URL_SAFE_NO_PAD
        .decode(e_b64)
        .map_err(|_| JwtError::InvalidKey)?;
    if n_bytes.is_empty() || e_bytes.is_empty() {
        return Err(JwtError::InvalidKey);
    }
    let n = BoxedUint::from_be_slice_vartime(&n_bytes);
    let e = BoxedUint::from_be_slice_vartime(&e_bytes);
    rsa::PublicKey::new(n, e).map_err(|_| JwtError::InvalidKey)
}

fn p256_key_from_jwk(jwk: &Jwk) -> Result<P256VerifyingKey, JwtError> {
    if jwk.crv.as_deref() != Some("P-256") {
        return Err(JwtError::InvalidKey);
    }
    let x_b64 = jwk.x.as_deref().ok_or(JwtError::InvalidKey)?;
    let y_b64 = jwk.y.as_deref().ok_or(JwtError::InvalidKey)?;
    let x = URL_SAFE_NO_PAD
        .decode(x_b64)
        .map_err(|_| JwtError::InvalidKey)?;
    let y = URL_SAFE_NO_PAD
        .decode(y_b64)
        .map_err(|_| JwtError::InvalidKey)?;
    if x.len() != 32 || y.len() != 32 {
        return Err(JwtError::InvalidKey);
    }
    let mut sec1 = [0u8; 65];
    sec1[0] = 0x04;
    sec1[1..33].copy_from_slice(&x);
    sec1[33..65].copy_from_slice(&y);
    P256VerifyingKey::from_sec1_bytes(&sec1).map_err(|_| JwtError::InvalidKey)
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    pub use p256::ecdsa::SigningKey as P256SigningKey;
    use p256::ecdsa::{Signature as P256Signature, VerifyingKey as P256VerifyingKey};
    use rsa::sha2::Sha256;
    use rsa::{BoxedUint, PrivateKey};
    use serde_json::json;
    use signature::Signer as _;

    pub const RSA_N: &str = "sfrfw6fvNmD-z8cwcNk5I5pPOJe0yzZlrG95Y5QwIV5rNA5prKXXv3TEIb3Bg7odQCPaS_6s0t34fl8P8gPYlzr3jXjQlq3pX3vJcVEAdI7NtVpL9dbrVH0vtP0NgTewcJXDtwpNC9y7pWwxp-2EbbVbvrz0rGPjV0q4fmLZWgAb96zenPkVecOBTFK_SL2vQtZWMLq1yTKmQm0a1ftkfF8EIRxh5VMzHicwMrNcLOGG-1BMHpRmf_2m21_Q_x6S6WIfTzAO5UpBrXn09hZPq-LCa2ASdJ6NMOu5CkFQ3T6T0qzmfQLKtKvuSY7rxUy_zWVs5jcFg4FDQVIuIAORGw";
    pub const RSA_E: &str = "AQAB";
    pub const RSA_D: &str = "IDDVdxBxQj8h51fKKacIYCmhSYWa5CRnGFyjMoETgX2P2z7-GwV188F9VfL5xMcNUlQJwDQEczFFqCmueyH580RtkO94nsA-1Q_RHAdAE1Te3P3DfmgMcWAhGFWqsyPs7DgSSZF55PrcD6v1gT-C88rZGLMZd_KrJFc17loXoODV9wwfNyMa5R67q9-1hWjt2T8bRmpgoQiT2EAtqFAX3XYRnTuXCt9oFbn0moRaQeVQdfyF8xwtT3KtrHXhPGPj6_SXrnuXuF7q46rJjp0D-zZgHVR2OeragBFprZZEK4l-dojopQvCl8KUUsIWl5x-HrhV7YvdIQJqQsk2V4faTQ";
    pub const RSA_P: &str = "1cdQgpIBqsOCYhRu40a-EajzphBl0qiDnSW72lpS5vU7UqTy6LYi_xPtzf0mClY63uCy4NLJtnbUZEhpp9AsLSa7Z5PPoIMj3skLzpwx014FtTFBpn16R4f6YyVTnxrwXUIAFbJ-lv7Va4Cg08mjZs1WwgA21jgHf9neg0Ryvw0";
    pub const RSA_Q: &str = "1SGTZNEBBt05MIaoKuYpOjrDMviiDWUZOwxMvc-Djj4nX7veZXIK-1WK9Ytj5smgYAG2w7ueRm9AG2eojwHkjtHP4O00sWDJTvTZ2WRzrrIhcTo8aG_Yd-r3c_UQCfGcNfAuBAfrMfBcsPO0btTAsGNL5FEM_OwtjW3KhxwBxsc";

    fn decode_uint(b64u: &str) -> BoxedUint {
        let bytes = URL_SAFE_NO_PAD.decode(b64u).expect("valid test base64url");
        BoxedUint::from_be_slice_vartime(&bytes)
    }

    pub fn rsa_private_key() -> PrivateKey {
        PrivateKey::from_components(
            decode_uint(RSA_N),
            decode_uint(RSA_E),
            decode_uint(RSA_D),
            vec![decode_uint(RSA_P), decode_uint(RSA_Q)],
        )
        .expect("valid test RSA private key")
    }

    pub fn sign_rs256(header: &serde_json::Value, claims: &serde_json::Value) -> String {
        let private_key = rsa_private_key();
        let h = URL_SAFE_NO_PAD.encode(serde_json::to_vec(header).unwrap());
        let c = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).unwrap());
        let signing_input = format!("{h}.{c}");
        let sig = private_key
            .pkcs1v15_sign::<Sha256>(signing_input.as_bytes())
            .expect("sign");
        format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(&sig))
    }

    pub fn sign_es256(
        signing_key: &P256SigningKey,
        header: &serde_json::Value,
        claims: &serde_json::Value,
    ) -> String {
        let h = URL_SAFE_NO_PAD.encode(serde_json::to_vec(header).unwrap());
        let c = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).unwrap());
        let signing_input = format!("{h}.{c}");
        let sig: P256Signature = signing_key.sign(signing_input.as_bytes());
        format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(sig.to_bytes()))
    }

    pub fn test_jwks(p256_vk: &P256VerifyingKey) -> String {
        let point = p256_vk.to_sec1_bytes();
        let x = URL_SAFE_NO_PAD.encode(&point[1..33]);
        let y = URL_SAFE_NO_PAD.encode(&point[33..65]);
        json!({
            "keys": [
                { "kty": "RSA", "kid": "rsa-1", "alg": "RS256", "use": "sig", "n": RSA_N, "e": RSA_E },
                { "kty": "EC", "kid": "ec-1", "alg": "ES256", "use": "sig", "crv": "P-256", "x": x, "y": y }
            ]
        })
        .to_string()
    }

    pub fn p256_signing_key() -> P256SigningKey {
        P256SigningKey::from_slice(&[7u8; 32]).expect("valid test P-256 scalar")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::test_support::*;
    use super::*;

    #[test]
    fn verifies_rs256_user_and_es256_service_token_and_rejects_forgeries() {
        let sk = p256_signing_key();
        let jwks = test_jwks(sk.verifying_key());
        let now = Timestamp::from_second(1_700_000_000).unwrap();
        let iss = "https://team.cloudflareaccess.com";
        let aud = "aud-tag-1";

        let user_jwt = sign_rs256(
            &json!({ "alg": "RS256", "kid": "rsa-1" }),
            &json!({
                "iss": iss,
                "aud": [aud],
                "exp": 1_700_000_600,
                "sub": "user-uuid-1",
                "email": "Alice@Example.com",
                "name": "Alice"
            }),
        );
        let verified_user = verify_cf_access_jwt(&user_jwt, &jwks, iss, aud, now).unwrap();
        assert_eq!(
            verified_user.identity,
            CfAccessIdentity::User {
                email: "Alice@Example.com".into(),
                subject: Some("user-uuid-1".into()),
                display_name: Some("Alice".into()),
            }
        );

        let service_jwt = sign_es256(
            &sk,
            &json!({ "alg": "ES256", "kid": "ec-1" }),
            &json!({
                "iss": "https://team.cloudflareaccess.com/",
                "aud": aud,
                "exp": 1_700_000_600,
                "common_name": "ci-runner@prod"
            }),
        );
        let verified_service = verify_cf_access_jwt(&service_jwt, &jwks, iss, aud, now).unwrap();
        assert_eq!(
            verified_service.identity,
            CfAccessIdentity::ServiceToken {
                common_name: "ci-runner@prod".into(),
                subject: None,
            }
        );

        let none_alg = format!(
            "{}.{}.sig",
            URL_SAFE_NO_PAD.encode(r#"{"alg":"none"}"#),
            URL_SAFE_NO_PAD.encode(r#"{"iss":"https://team.cloudflareaccess.com","aud":"aud-tag-1","exp":1700000600,"email":"a@b"}"#)
        );
        assert!(matches!(
            verify_cf_access_jwt(&none_alg, &jwks, iss, aud, now),
            Err(JwtError::UnsupportedAlgorithm(_))
        ));

        let mut parts: Vec<String> = user_jwt.split('.').map(str::to_owned).collect();
        parts[1] = URL_SAFE_NO_PAD.encode(r#"{"iss":"https://team.cloudflareaccess.com","aud":"aud-tag-1","exp":1700000600,"email":"evil@example.com"}"#);
        let tampered = parts.join(".");
        assert_eq!(
            verify_cf_access_jwt(&tampered, &jwks, iss, aud, now),
            Err(JwtError::InvalidSignature)
        );

        let expired = sign_es256(
            &sk,
            &json!({ "alg": "ES256", "kid": "ec-1" }),
            &json!({ "iss": iss, "aud": [aud], "exp": 1_700_000_000, "email": "a@b.c" }),
        );
        assert_eq!(
            verify_cf_access_jwt(&expired, &jwks, iss, aud, now),
            Err(JwtError::Expired)
        );

        let wrong_aud = sign_es256(
            &sk,
            &json!({ "alg": "ES256", "kid": "ec-1" }),
            &json!({ "iss": iss, "aud": ["other-aud"], "exp": 1_700_000_600, "email": "a@b.c" }),
        );
        assert_eq!(
            verify_cf_access_jwt(&wrong_aud, &jwks, iss, aud, now),
            Err(JwtError::InvalidAudience)
        );

        let wrong_iss = sign_es256(
            &sk,
            &json!({ "alg": "ES256", "kid": "ec-1" }),
            &json!({ "iss": "https://other.cloudflareaccess.com", "aud": [aud], "exp": 1_700_000_600, "email": "a@b.c" }),
        );
        assert_eq!(
            verify_cf_access_jwt(&wrong_iss, &jwks, iss, aud, now),
            Err(JwtError::InvalidIssuer)
        );
    }
}
