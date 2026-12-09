use std::fmt;

pub const SESSION_COOKIE_NAME: &str = "quadratique_session";
pub const OAUTH_STATE_COOKIE_NAME: &str = "quadratique_oauth_state";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub scheme: String,
    pub host: String,
    pub port: u16,
}

impl Origin {
    pub fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        if raw.is_empty()
            || raw == "null"
            || raw.contains(['@', '?', '#', '/', '\\']) && !raw.contains("://")
        {
            return None;
        }
        let (raw_scheme, authority) = raw.split_once("://")?;
        if authority.is_empty()
            || authority.contains(['/', '?', '#', '\\', '@'])
            || authority.chars().any(char::is_whitespace)
        {
            return None;
        }
        let scheme = raw_scheme.to_ascii_lowercase();
        let default_port = match scheme.as_str() {
            "http" => 80,
            "https" => 443,
            _ => return None,
        };
        let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
            let (addr, tail) = rest.split_once(']')?;
            if addr.is_empty() {
                return None;
            }
            let port = if tail.is_empty() {
                default_port
            } else {
                let p = tail.strip_prefix(':')?;
                p.parse::<u16>().ok()?
            };
            (format!("[{}]", addr.to_ascii_lowercase()), port)
        } else if let Some((h, p)) = authority.split_once(':') {
            if h.is_empty() {
                return None;
            }
            let port = p.parse::<u16>().ok()?;
            (h.to_ascii_lowercase(), port)
        } else {
            (authority.to_ascii_lowercase(), default_port)
        };
        Some(Origin { scheme, host, port })
    }

    pub fn is_https(&self) -> bool {
        self.scheme == "https"
    }

    pub fn authority(&self) -> String {
        let default_port = if self.is_https() { 443 } else { 80 };
        if self.port == default_port {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://{}", self.scheme, self.authority())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CsrfError {
    MissingOrigin,
    OriginMismatch,
}

impl fmt::Display for CsrfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CsrfError::MissingOrigin => f.write_str("missing Origin header"),
            CsrfError::OriginMismatch => f.write_str("Origin does not match server origin"),
        }
    }
}

impl std::error::Error for CsrfError {}

pub fn exact_origin_matches(origin_header: &str, expected: &Origin) -> bool {
    Origin::parse(origin_header).as_ref() == Some(expected)
}

pub fn validate_origin(
    origin_header: Option<&str>,
    expected: &Origin,
    require_origin: bool,
) -> Result<(), CsrfError> {
    match origin_header {
        Some(raw) => {
            if exact_origin_matches(raw, expected) {
                Ok(())
            } else {
                Err(CsrfError::OriginMismatch)
            }
        }
        None => {
            if require_origin {
                Err(CsrfError::MissingOrigin)
            } else {
                Ok(())
            }
        }
    }
}

pub fn cookie_value<'a>(cookie_header: &'a str, name: &str) -> Option<&'a str> {
    for part in cookie_header.split(';') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        if key.trim() == name {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    None
}

pub fn format_cookie(
    name: &str,
    value: &str,
    max_age_secs: i64,
    secure: bool,
    path: &str,
) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!(
        "{name}={value}; Path={path}; HttpOnly; SameSite=Lax; Max-Age={max_age_secs}{secure_attr}"
    )
}

pub fn clear_cookie(name: &str, secure: bool, path: &str) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!(
        "{name}=; Path={path}; HttpOnly; SameSite=Lax; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT{secure_attr}"
    )
}

pub fn parse_https_or_loopback_uri(uri: &http::Uri) -> Result<(bool, String, u16), String> {
    let authority = uri
        .authority()
        .ok_or_else(|| format!("{uri} is missing a host"))?;
    if authority.as_str().contains('@') {
        return Err(format!("{uri} must not embed credentials"));
    }
    let raw_host = uri
        .host()
        .ok_or_else(|| format!("{uri} is missing a host"))?;
    let host = raw_host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    let secure = match uri.scheme_str() {
        Some("https") => true,
        Some("http") if matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") => false,
        Some(scheme) => {
            return Err(format!("refusing non-HTTPS URL with scheme {scheme:?}"));
        }
        None => return Err(format!("URL {uri} is missing a scheme")),
    };
    let port = uri.port_u16().unwrap_or(if secure { 443 } else { 80 });
    Ok((secure, host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_origin_matches_canonical_scheme_host_port_and_rejects_mismatches() {
        let expected = Origin::parse("https://board.example.com").unwrap();
        assert_eq!(
            validate_origin(Some("https://Board.Example.com:443"), &expected, true),
            Ok(())
        );
        assert_eq!(
            validate_origin(Some("http://board.example.com"), &expected, true),
            Err(CsrfError::OriginMismatch)
        );
        assert_eq!(
            validate_origin(Some("https://board.example.com:8443"), &expected, true),
            Err(CsrfError::OriginMismatch)
        );
        assert_eq!(
            validate_origin(Some("null"), &expected, true),
            Err(CsrfError::OriginMismatch)
        );
        assert_eq!(
            validate_origin(Some("https://board.example.com/path"), &expected, true),
            Err(CsrfError::OriginMismatch)
        );
        assert_eq!(
            validate_origin(None, &expected, true),
            Err(CsrfError::MissingOrigin)
        );
        assert_eq!(validate_origin(None, &expected, false), Ok(()));
    }

    #[test]
    fn parses_cookies_without_matching_substrings() {
        let header = "other=1; quadratique_session_old=wrong; quadratique_session=tok123";
        assert_eq!(cookie_value(header, SESSION_COOKIE_NAME), Some("tok123"));
        assert_eq!(cookie_value(header, "missing"), None);
    }
}
