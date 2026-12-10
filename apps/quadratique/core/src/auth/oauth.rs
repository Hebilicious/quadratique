use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OAuthProviderKind {
    GitHub,
    GitLab,
    Forgejo,
    Custom,
}

#[derive(Clone, PartialEq, Eq)]
pub struct OAuthProviderConfig {
    pub kind: OAuthProviderKind,
    pub authorize_url: String,
    pub token_url: String,
    pub userinfo_url: String,
    pub emails_url: Option<String>,
    pub client_id: String,
    pub client_secret: String,
    pub scope: String,
}

impl fmt::Debug for OAuthProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthProviderConfig")
            .field("kind", &self.kind)
            .field("authorize_url", &self.authorize_url)
            .field("token_url", &self.token_url)
            .field("userinfo_url", &self.userinfo_url)
            .field("emails_url", &self.emails_url)
            .field("client_id", &self.client_id)
            .field("client_secret", &"[REDACTED]")
            .field("scope", &self.scope)
            .finish()
    }
}

impl OAuthProviderConfig {
    pub fn github(client_id: impl Into<String>, client_secret: impl Into<String>) -> Self {
        Self {
            kind: OAuthProviderKind::GitHub,
            authorize_url: "https://github.com/login/oauth/authorize".into(),
            token_url: "https://github.com/login/oauth/access_token".into(),
            userinfo_url: "https://api.github.com/user".into(),
            emails_url: Some("https://api.github.com/user/emails".into()),
            client_id: client_id.into(),
            client_secret: client_secret.into(),
            scope: "read:user user:email".into(),
        }
    }

    pub fn gitlab(
        base_url: &str,
        client_id: impl Into<String>,
        client_secret: impl Into<String>,
    ) -> Self {
        let base = base_url.trim_end_matches('/');
        Self {
            kind: OAuthProviderKind::GitLab,
            authorize_url: format!("{base}/oauth/authorize"),
            token_url: format!("{base}/oauth/token"),
            userinfo_url: format!("{base}/api/v4/user"),
            emails_url: None,
            client_id: client_id.into(),
            client_secret: client_secret.into(),
            scope: "read_user".into(),
        }
    }

    pub fn forgejo(
        base_url: &str,
        client_id: impl Into<String>,
        client_secret: impl Into<String>,
    ) -> Self {
        let base = base_url.trim_end_matches('/');
        Self {
            kind: OAuthProviderKind::Forgejo,
            authorize_url: format!("{base}/login/oauth/authorize"),
            token_url: format!("{base}/login/oauth/access_token"),
            userinfo_url: format!("{base}/api/v1/user"),
            emails_url: None,
            client_id: client_id.into(),
            client_secret: client_secret.into(),
            scope: "read:user".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthProfile {
    pub login: String,
    pub email: Option<String>,
    pub display_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthError(pub String);

impl fmt::Display for OAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OAuthError {}

pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

pub fn build_authorize_url(
    config: &OAuthProviderConfig,
    redirect_uri: &str,
    state: &str,
    code_verifier: &str,
) -> String {
    let challenge = pkce_challenge(code_verifier);
    let separator = if config.authorize_url.contains('?') {
        "&"
    } else {
        "?"
    };
    let query = encode_form(&[
        ("client_id", config.client_id.as_str()),
        ("redirect_uri", redirect_uri),
        ("response_type", "code"),
        ("scope", config.scope.as_str()),
        ("state", state),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
    ]);
    format!("{}{separator}{query}", config.authorize_url)
}

pub fn token_exchange_body(
    config: &OAuthProviderConfig,
    code: &str,
    redirect_uri: &str,
    code_verifier: &str,
) -> String {
    encode_form(&[
        ("grant_type", "authorization_code"),
        ("client_id", config.client_id.as_str()),
        ("client_secret", config.client_secret.as_str()),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("code_verifier", code_verifier),
    ])
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

pub fn parse_token_response(body: &str) -> Result<String, OAuthError> {
    if let Ok(parsed) = serde_json::from_str::<TokenResponse>(body) {
        if let Some(token) = parsed.access_token.filter(|s| !s.is_empty()) {
            return Ok(token);
        }
        let message = parsed
            .error_description
            .or(parsed.error)
            .unwrap_or_else(|| "OAuth provider returned no access token".into());
        return Err(OAuthError(message));
    }
    Err(OAuthError(
        "OAuth provider returned an invalid token payload".into(),
    ))
}

#[derive(Deserialize)]
struct RawProfile {
    login: Option<String>,
    username: Option<String>,
    preferred_username: Option<String>,
    email: Option<String>,
    name: Option<String>,
    display_name: Option<String>,
}

#[derive(Deserialize)]
struct GitHubEmail {
    email: String,
    primary: Option<bool>,
    verified: Option<bool>,
}

pub fn parse_userinfo(
    kind: OAuthProviderKind,
    user_json: &str,
    emails_json: Option<&str>,
) -> Result<OAuthProfile, OAuthError> {
    let profile: RawProfile = serde_json::from_str(user_json)
        .map_err(|e| OAuthError(format!("invalid OAuth user profile: {e}")))?;
    let raw_login = match kind {
        OAuthProviderKind::GitHub => profile.login,
        OAuthProviderKind::GitLab => profile.username.or(profile.login),
        OAuthProviderKind::Forgejo | OAuthProviderKind::Custom => profile
            .username
            .or(profile.login)
            .or(profile.preferred_username),
    };
    let login = raw_login
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| OAuthError("OAuth user profile lacks a username/login".into()))?;

    let mut email = super::non_empty_trimmed(profile.email.as_deref());
    if email.is_none()
        && let Some(raw_emails) = emails_json
        && let Ok(entries) = serde_json::from_str::<Vec<GitHubEmail>>(raw_emails)
    {
        email = entries
            .iter()
            .filter(|e| e.verified == Some(true))
            .max_by_key(|e| e.primary == Some(true))
            .and_then(|e| super::non_empty_trimmed(Some(&e.email)));
    }
    let display_name = super::non_empty_trimmed(profile.display_name.as_deref())
        .or_else(|| super::non_empty_trimmed(profile.name.as_deref()));

    Ok(OAuthProfile {
        login,
        email,
        display_name,
    })
}

pub fn sanitize_redirect_to(raw: Option<&str>) -> String {
    let Some(raw) = raw else {
        return "/".into();
    };
    let trimmed = raw.trim();
    if trimmed.starts_with('/')
        && !trimmed.starts_with("//")
        && !trimmed.starts_with("/\\")
        && !trimmed.chars().any(|c| c.is_control())
    {
        trimmed.to_owned()
    } else {
        "/".into()
    }
}

pub fn percent_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    push_percent_encoded(&mut out, input);
    out
}

pub fn encode_form(pairs: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (index, (k, v)) in pairs.iter().enumerate() {
        if index > 0 {
            out.push('&');
        }
        push_percent_encoded(&mut out, k);
        out.push('=');
        push_percent_encoded(&mut out, v);
    }
    out
}

fn push_percent_encoded(out: &mut String, input: &str) {
    for &byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{byte:02X}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_redirect_targets_and_extracts_github_primary_email() {
        assert_eq!(sanitize_redirect_to(Some("/DEM/all")), "/DEM/all");
        assert_eq!(sanitize_redirect_to(Some("https://evil.com")), "/");
        assert_eq!(sanitize_redirect_to(Some("//evil.com")), "/");
        assert_eq!(sanitize_redirect_to(Some("/\\evil")), "/");

        let profile = parse_userinfo(
            OAuthProviderKind::GitHub,
            r#"{"login":"Alice","name":"Alice Developer"}"#,
            Some(
                r#"[{"email":"secondary@example.com","primary":false,"verified":true},{"email":"primary@example.com","primary":true,"verified":true}]"#,
            ),
        )
        .unwrap();
        assert_eq!(profile.login, "alice");
        assert_eq!(profile.email.as_deref(), Some("primary@example.com"));
        assert_eq!(profile.display_name.as_deref(), Some("Alice Developer"));
    }
}
