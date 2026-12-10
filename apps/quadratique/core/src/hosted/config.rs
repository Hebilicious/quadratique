use std::fmt;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use http::Uri;

use super::{
    CfAccessConfig, DEFAULT_SESSION_TTL_SECS, HttpJwksProvider, OAuthConfig, OAuthHttpClient,
};
use crate::auth::csrf::{Origin, parse_https_or_loopback_uri};
use crate::auth::oauth::{OAuthProviderConfig, OAuthProviderKind};
use crate::forge::ForgeWebhookSecrets;
use crate::forge::api::{ForgeAuth, ForgeCredentials, ForgeHostConfig};
use crate::git::remote::ForgeKind;

pub const DEFAULT_RECONCILE_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedCfAccessOptions {
    pub issuer: String,
    pub audience: String,
    pub jwks_url: Option<String>,
}

impl ParsedCfAccessOptions {
    pub fn into_config(self, http: Arc<dyn OAuthHttpClient>) -> CfAccessConfig {
        let jwks = Arc::new(HttpJwksProvider::for_cf_access(
            &self.issuer,
            self.jwks_url.as_deref(),
            http,
        ));
        CfAccessConfig {
            issuer: self.issuer,
            audience: self.audience,
            jwks,
        }
    }
}

#[derive(Clone)]
pub struct ParsedOAuthOptions {
    pub provider: OAuthProviderConfig,
    pub admin_login: Option<String>,
    pub session_ttl_secs: i64,
}

impl ParsedOAuthOptions {
    pub fn into_config(self, http: Arc<dyn OAuthHttpClient>) -> OAuthConfig {
        OAuthConfig {
            provider: self.provider,
            admin_login: self.admin_login,
            http,
            session_ttl_secs: self.session_ttl_secs,
        }
    }
}

impl fmt::Debug for ParsedOAuthOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParsedOAuthOptions")
            .field("kind", &self.provider.kind)
            .field("authorize_url", &self.provider.authorize_url)
            .field("token_url", &self.provider.token_url)
            .field("userinfo_url", &self.provider.userinfo_url)
            .field("admin_login", &self.admin_login)
            .field("session_ttl_secs", &self.session_ttl_secs)
            .finish()
    }
}

#[derive(Clone)]
pub struct ParsedForgeOptions {
    pub credentials: ForgeCredentials,
    pub webhook_secrets: ForgeWebhookSecrets,
    pub reconcile_interval: Option<Duration>,
}

impl fmt::Debug for ParsedForgeOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParsedForgeOptions")
            .field("has_github_webhook", &self.webhook_secrets.github.is_some())
            .field("has_gitlab_webhook", &self.webhook_secrets.gitlab.is_some())
            .field(
                "has_forgejo_webhook",
                &self.webhook_secrets.forgejo.is_some(),
            )
            .field(
                "has_bitbucket_webhook",
                &self.webhook_secrets.bitbucket.is_some(),
            )
            .field("reconcile_interval", &self.reconcile_interval)
            .finish()
    }
}

pub fn validate_auth_modes(
    has_cf_access: bool,
    has_oauth: bool,
    allow_token_only: bool,
    has_bootstrap_token: bool,
) -> Result<(), String> {
    if !has_cf_access && !has_oauth && !allow_token_only && !has_bootstrap_token {
        return Err(
            "hosted server requires Cloudflare Access, built-in OAuth, a bootstrap token, or explicit --allow-token-only / QUADRATIQUE_ALLOW_TOKEN_ONLY=true".into(),
        );
    }
    Ok(())
}

pub fn parse_bootstrap_token(
    env_str: &impl Fn(&str) -> Result<Option<String>, String>,
    read_file: Option<SecretFileReader<'_>>,
) -> Result<Option<String>, String> {
    let Some(token) = read_secret(
        env_str,
        read_file,
        "QUADRATIQUE_BOOTSTRAP_TOKEN",
        "QUADRATIQUE_BOOTSTRAP_TOKEN_FILE",
    )?
    else {
        return Ok(None);
    };
    let trimmed = token.trim().to_owned();
    if trimmed.len() < 16 || trimmed.chars().any(char::is_whitespace) {
        return Err(
            "QUADRATIQUE_BOOTSTRAP_TOKEN(_FILE) must be at least 16 non-whitespace characters"
                .into(),
        );
    }
    Ok(Some(trimmed))
}

pub fn parse_public_origin(raw: &str) -> Result<Origin, String> {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_suffix('/').unwrap_or(trimmed);
    let uri: Uri = stripped
        .parse()
        .map_err(|error| format!("invalid public origin {raw:?}: {error}"))?;
    parse_https_or_loopback_uri(&uri)?;
    if !uri.path().is_empty() && uri.path() != "/" {
        return Err(format!("public origin {raw:?} must not contain a path"));
    }
    if uri.query().is_some() {
        return Err(format!(
            "public origin {raw:?} must not contain a query string"
        ));
    }
    Origin::parse(stripped)
        .ok_or_else(|| format!("invalid public origin {raw:?}: expected http(s)://host[:port]"))
}

pub fn validate_url(name: &str, raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let uri: Uri = trimmed
        .parse()
        .map_err(|error| format!("invalid URL in {name}: {error}"))?;
    parse_https_or_loopback_uri(&uri).map_err(|why| format!("invalid URL in {name}: {why}"))?;
    Ok(trimmed.to_owned())
}

pub fn parse_bool(name: &str, raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Ok(true),
        "0" | "false" | "no" => Ok(false),
        _ => Err(format!(
            "{name} must be a boolean (true/false/1/0), got {raw:?}"
        )),
    }
}

pub fn parse_int<T: FromStr>(name: &str, raw: &str) -> Result<T, String> {
    raw.trim()
        .parse::<T>()
        .map_err(|_| format!("{name} must be a valid integer, got {raw:?}"))
}

pub fn parse_bounded<T>(name: &str, raw: &str, min: T, max: T) -> Result<T, String>
where
    T: FromStr + PartialOrd + fmt::Display,
{
    let val: T = parse_int(name, raw)?;
    if val < min || val > max {
        return Err(format!("{name} must be between {min} and {max}, got {val}"));
    }
    Ok(val)
}

pub type SecretFileReader<'a> = &'a dyn Fn(&str) -> Result<String, String>;

pub fn read_secret<'a>(
    env_str: &impl Fn(&str) -> Result<Option<String>, String>,
    read_file: Option<SecretFileReader<'a>>,
    var: &'a str,
    file_var: &'a str,
) -> Result<Option<String>, String> {
    let direct = env_str(var)?;
    let file = env_str(file_var)?;
    match (direct, file) {
        (Some(_), Some(_)) => Err(format!("cannot set both {var} and {file_var}")),
        (Some(val), None) => Ok(Some(val)),
        (None, Some(path)) => {
            let Some(reader) = read_file else {
                return Err(format!(
                    "{file_var} cannot be read from disk in this runtime; set {var} instead"
                ));
            };
            let content = reader(&path)
                .map_err(|error| format!("reading secret file {file_var}={path:?}: {error}"))?;
            let trimmed = content.trim();
            if trimmed.is_empty() {
                return Err(format!("secret file {file_var}={path:?} is empty"));
            }
            Ok(Some(trimmed.to_owned()))
        }
        (None, None) => Ok(None),
    }
}

pub fn parse_cf_access(
    env_str: &impl Fn(&str) -> Result<Option<String>, String>,
) -> Result<Option<ParsedCfAccessOptions>, String> {
    let issuer = env_str("QUADRATIQUE_CF_ACCESS_ISSUER")?;
    let audience = env_str("QUADRATIQUE_CF_ACCESS_AUDIENCE")?;
    let jwks_url = env_str("QUADRATIQUE_CF_ACCESS_JWKS_URL")?;
    match (issuer, audience, jwks_url) {
        (None, None, None) => Ok(None),
        (Some(issuer), Some(audience), jwks_url) => {
            let issuer = validate_url("QUADRATIQUE_CF_ACCESS_ISSUER", &issuer)?;
            let jwks_url = jwks_url
                .map(|url| validate_url("QUADRATIQUE_CF_ACCESS_JWKS_URL", &url))
                .transpose()?;
            Ok(Some(ParsedCfAccessOptions {
                issuer,
                audience,
                jwks_url,
            }))
        }
        _ => Err(
            "QUADRATIQUE_CF_ACCESS_ISSUER and QUADRATIQUE_CF_ACCESS_AUDIENCE must both be set when configuring Cloudflare Access".into(),
        ),
    }
}

pub fn parse_oauth(
    env_str: &impl Fn(&str) -> Result<Option<String>, String>,
    read_file: Option<SecretFileReader<'_>>,
) -> Result<Option<ParsedOAuthOptions>, String> {
    let provider_kind = env_str("QUADRATIQUE_OAUTH_PROVIDER")?;
    let client_id = env_str("QUADRATIQUE_OAUTH_CLIENT_ID")?;
    let client_secret = read_secret(
        env_str,
        read_file,
        "QUADRATIQUE_OAUTH_CLIENT_SECRET",
        "QUADRATIQUE_OAUTH_CLIENT_SECRET_FILE",
    )?;
    let admin_login = match env_str("ADMIN_LOGIN")? {
        Some(v) => Some(v),
        None => env_str("QUADRATIQUE_ADMIN_LOGIN")?,
    };
    let Some(provider_raw) = provider_kind else {
        if client_id.is_some() || client_secret.is_some() || admin_login.is_some() {
            return Err(
                "QUADRATIQUE_OAUTH_PROVIDER is required when OAuth client or ADMIN_LOGIN variables are set".into(),
            );
        }
        return Ok(None);
    };
    let client_id = client_id
        .ok_or("QUADRATIQUE_OAUTH_CLIENT_ID is required with QUADRATIQUE_OAUTH_PROVIDER")?;
    let client_secret = client_secret.ok_or(
        "QUADRATIQUE_OAUTH_CLIENT_SECRET or _FILE is required with QUADRATIQUE_OAUTH_PROVIDER",
    )?;

    let provider = match provider_raw.to_ascii_lowercase().as_str() {
        "github" => {
            if let Some(base) = env_str("QUADRATIQUE_OAUTH_BASE_URL")? {
                let base = validate_url("QUADRATIQUE_OAUTH_BASE_URL", &base)?;
                let mut cfg = OAuthProviderConfig::github(client_id, client_secret);
                cfg.authorize_url = format!("{base}/login/oauth/authorize");
                cfg.token_url = format!("{base}/login/oauth/access_token");
                cfg.userinfo_url = format!("{base}/api/v3/user");
                cfg.emails_url = Some(format!("{base}/api/v3/user/emails"));
                cfg
            } else {
                OAuthProviderConfig::github(client_id, client_secret)
            }
        }
        "gitlab" => {
            let base = env_str("QUADRATIQUE_OAUTH_BASE_URL")?
                .unwrap_or_else(|| "https://gitlab.com".into());
            let base = validate_url("QUADRATIQUE_OAUTH_BASE_URL", &base)?;
            OAuthProviderConfig::gitlab(&base, client_id, client_secret)
        }
        "forgejo" | "gitea" => {
            let base = env_str("QUADRATIQUE_OAUTH_BASE_URL")?
                .ok_or("QUADRATIQUE_OAUTH_BASE_URL is required for forgejo/gitea OAuth")?;
            let base = validate_url("QUADRATIQUE_OAUTH_BASE_URL", &base)?;
            OAuthProviderConfig::forgejo(&base, client_id, client_secret)
        }
        "custom" => {
            let required_url = |var: &str| -> Result<String, String> {
                let raw =
                    env_str(var)?.ok_or_else(|| format!("{var} is required for custom OAuth"))?;
                validate_url(var, &raw)
            };
            let authorize_url = required_url("QUADRATIQUE_OAUTH_AUTHORIZE_URL")?;
            let token_url = required_url("QUADRATIQUE_OAUTH_TOKEN_URL")?;
            let userinfo_url = required_url("QUADRATIQUE_OAUTH_USERINFO_URL")?;
            let emails_url = env_str("QUADRATIQUE_OAUTH_EMAILS_URL")?
                .map(|u| validate_url("QUADRATIQUE_OAUTH_EMAILS_URL", &u))
                .transpose()?;
            let scope = env_str("QUADRATIQUE_OAUTH_SCOPE")?.unwrap_or_else(|| "read:user".into());
            OAuthProviderConfig {
                kind: OAuthProviderKind::Custom,
                authorize_url,
                token_url,
                userinfo_url,
                emails_url,
                client_id,
                client_secret,
                scope,
            }
        }
        other => {
            return Err(format!(
                "unknown QUADRATIQUE_OAUTH_PROVIDER {other:?} (expected github, gitlab, forgejo, gitea, or custom)"
            ));
        }
    };

    let session_ttl_secs = match env_str("QUADRATIQUE_SESSION_TTL_SECS")? {
        Some(raw) => parse_bounded("QUADRATIQUE_SESSION_TTL_SECS", &raw, 1, i64::MAX)?,
        None => DEFAULT_SESSION_TTL_SECS,
    };

    Ok(Some(ParsedOAuthOptions {
        provider,
        admin_login,
        session_ttl_secs,
    }))
}

pub fn parse_forge(
    env_str: &impl Fn(&str) -> Result<Option<String>, String>,
    read_file: Option<SecretFileReader<'_>>,
    reconcile_secs: Option<u64>,
) -> Result<Option<ParsedForgeOptions>, String> {
    let mut credentials = ForgeCredentials::default();
    let mut has_any = false;

    let app_id = env_str("QUADRATIQUE_GITHUB_APP_ID")?;
    let installation_id = env_str("QUADRATIQUE_GITHUB_INSTALLATION_ID")?;
    let private_key_raw = read_secret(
        env_str,
        read_file,
        "QUADRATIQUE_GITHUB_PRIVATE_KEY",
        "QUADRATIQUE_GITHUB_PRIVATE_KEY_FILE",
    )?;
    let gh_token = read_secret(
        env_str,
        read_file,
        "QUADRATIQUE_GITHUB_TOKEN",
        "QUADRATIQUE_GITHUB_TOKEN_FILE",
    )?;
    let gh_host = env_str("QUADRATIQUE_GITHUB_HOST")?.unwrap_or_else(|| "github.com".into());
    let gh_api_base = env_str("QUADRATIQUE_GITHUB_API_BASE")?
        .map(|u| validate_url("QUADRATIQUE_GITHUB_API_BASE", &u))
        .transpose()?;

    match (app_id, installation_id, private_key_raw) {
        (Some(app_id), Some(installation_id), Some(key_raw)) => {
            if gh_token.is_some() {
                return Err(
                    "cannot set both GitHub App credentials and QUADRATIQUE_GITHUB_TOKEN".into(),
                );
            }
            let private_key_pem = if key_raw.contains("\\n") && !key_raw.contains('\n') {
                key_raw.replace("\\n", "\n")
            } else {
                key_raw
            };
            credentials = match gh_api_base {
                Some(api_base) => credentials.with_host(
                    gh_host,
                    ForgeHostConfig {
                        forge: ForgeKind::GitHub,
                        api_base,
                        auth: ForgeAuth::GitHubApp {
                            app_id,
                            installation_id,
                            private_key_pem,
                        },
                    },
                ),
                None => {
                    credentials.with_github_app(&gh_host, app_id, installation_id, private_key_pem)
                }
            };
            has_any = true;
        }
        (None, None, None) => {
            if let Some(token) = gh_token {
                let api_base = gh_api_base
                    .unwrap_or_else(|| ForgeCredentials::default_github_api_base(&gh_host));
                credentials = credentials.with_token(&gh_host, ForgeKind::GitHub, api_base, token);
                has_any = true;
            }
        }
        _ => {
            return Err(
                "QUADRATIQUE_GITHUB_APP_ID, QUADRATIQUE_GITHUB_INSTALLATION_ID, and QUADRATIQUE_GITHUB_PRIVATE_KEY(_FILE) must all be set together".into(),
            );
        }
    }

    for (token_var, token_file_var, host_var, default_host, api_var, forge, default_suffix) in [
        (
            "QUADRATIQUE_GITLAB_TOKEN",
            "QUADRATIQUE_GITLAB_TOKEN_FILE",
            "QUADRATIQUE_GITLAB_HOST",
            "gitlab.com",
            "QUADRATIQUE_GITLAB_API_BASE",
            ForgeKind::GitLab,
            "/api/v4",
        ),
        (
            "QUADRATIQUE_FORGEJO_TOKEN",
            "QUADRATIQUE_FORGEJO_TOKEN_FILE",
            "QUADRATIQUE_FORGEJO_HOST",
            "codeberg.org",
            "QUADRATIQUE_FORGEJO_API_BASE",
            ForgeKind::Forgejo,
            "/api/v1",
        ),
        (
            "QUADRATIQUE_BITBUCKET_TOKEN",
            "QUADRATIQUE_BITBUCKET_TOKEN_FILE",
            "QUADRATIQUE_BITBUCKET_HOST",
            "bitbucket.org",
            "QUADRATIQUE_BITBUCKET_API_BASE",
            ForgeKind::Bitbucket,
            "",
        ),
    ] {
        if let Some(token) = read_secret(env_str, read_file, token_var, token_file_var)? {
            let host = env_str(host_var)?.unwrap_or_else(|| default_host.to_owned());
            let api_base = match env_str(api_var)? {
                Some(u) => validate_url(api_var, &u)?,
                None if matches!(forge, ForgeKind::Bitbucket) => {
                    "https://api.bitbucket.org/2.0".to_owned()
                }
                None => format!("https://{host}{default_suffix}"),
            };
            credentials = credentials.with_token(&host, forge, api_base, token);
            has_any = true;
        }
    }

    let github_secret = read_secret(
        env_str,
        read_file,
        "QUADRATIQUE_WEBHOOK_SECRET_GITHUB",
        "QUADRATIQUE_WEBHOOK_SECRET_GITHUB_FILE",
    )?;
    let gitlab_secret = read_secret(
        env_str,
        read_file,
        "QUADRATIQUE_WEBHOOK_SECRET_GITLAB",
        "QUADRATIQUE_WEBHOOK_SECRET_GITLAB_FILE",
    )?;
    let forgejo_secret = match read_secret(
        env_str,
        read_file,
        "QUADRATIQUE_WEBHOOK_SECRET_FORGEJO",
        "QUADRATIQUE_WEBHOOK_SECRET_FORGEJO_FILE",
    )? {
        Some(s) => Some(s),
        None => read_secret(
            env_str,
            read_file,
            "QUADRATIQUE_WEBHOOK_SECRET_GITEA",
            "QUADRATIQUE_WEBHOOK_SECRET_GITEA_FILE",
        )?,
    };
    let bitbucket_secret = read_secret(
        env_str,
        read_file,
        "QUADRATIQUE_WEBHOOK_SECRET_BITBUCKET",
        "QUADRATIQUE_WEBHOOK_SECRET_BITBUCKET_FILE",
    )?;

    if github_secret.is_some()
        || gitlab_secret.is_some()
        || forgejo_secret.is_some()
        || bitbucket_secret.is_some()
    {
        has_any = true;
    }

    if !has_any {
        return Ok(None);
    }

    let reconcile_interval = match reconcile_secs {
        Some(0) => None,
        Some(secs) => Some(Duration::from_secs(secs)),
        None => Some(DEFAULT_RECONCILE_INTERVAL),
    };

    Ok(Some(ParsedForgeOptions {
        credentials,
        webhook_secrets: ForgeWebhookSecrets {
            github: github_secret,
            gitlab: gitlab_secret,
            forgejo: forgejo_secret,
            bitbucket: bitbucket_secret,
        },
        reconcile_interval,
    }))
}
