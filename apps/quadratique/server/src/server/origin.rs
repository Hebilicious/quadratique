//! A named origin for the web app, behind the owner's reverse proxy: `quadratique server origin set
//! http://quadratique.localhost` keeps it in `origin` in the data folder, and the web app then also answers a request
//! whose `Host` names it, and pairs browsers there. Only names under `localhost` are taken: browsers resolve them to the
//! loopback interface without asking DNS, so no site of the internet can make a browser send that `Host`.
//! docs/decisions/0005-a-named-origin-behind-a-reverse-proxy.md.

use std::fmt;

use crate::home::{self, Prepared};

use super::address;

/// `origin` holds one origin and a line end: anything longer is not one.
const ORIGIN_FILE_LIMIT: u64 = 512;
/// The longest host name DNS allows; a browser refuses a longer one.
const HOST_LIMIT: usize = 253;
const LOCALHOST: &str = "localhost";

/// `http` or `https`, a host that is `localhost` or ends in `.localhost`, and a port when it is not the scheme's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedOrigin {
    secure: bool,
    host: String,
    port: Option<u16>,
}

impl NamedOrigin {
    /// Reads an origin as a person writes it. The scheme and the host are case-insensitive, one `/` may end it, and a
    /// port that is the scheme's own is dropped, as a browser drops it from `Host` and `Origin`.
    pub fn parse(text: &str) -> Result<NamedOrigin, String> {
        let text = text.trim();
        let lower = text.to_ascii_lowercase();
        let (secure, rest) = if let Some(rest) = lower.strip_prefix("http://") {
            (false, rest)
        } else if let Some(rest) = lower.strip_prefix("https://") {
            (true, rest)
        } else {
            return Err(format!(
                "{text} does not start with http:// or https://; give an origin such as http://quadratique.localhost"
            ));
        };
        let refusal = |why: &str| {
            Err(format!(
                "{text} {why}; give only a scheme, a host and a port, such as http://quadratique.localhost"
            ))
        };
        if rest.contains('#') {
            return refusal("has a fragment (#)");
        }
        if rest.contains('?') {
            return refusal("has a query (?)");
        }
        let authority = rest.strip_suffix('/').unwrap_or(rest);
        if authority.contains('/') {
            return refusal("has a path");
        }
        if authority.contains('@') {
            return refusal("has a user name (@)");
        }
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        };
        let port = match port {
            None => None,
            Some(port) => match port.parse::<u16>() {
                Ok(number) if number != 0 && port.bytes().all(|byte| byte.is_ascii_digit()) => {
                    Some(number)
                }
                _ => {
                    return refusal(&format!(
                        "has a port ({port}) that is not a number from 1 to 65535"
                    ));
                }
            },
        };
        if !is_host_name(host) {
            return Err(format!(
                "{text} does not name a host such as quadratique.localhost: a host has letters, digits and '-', in parts \
                 separated by '.'"
            ));
        }
        if host != LOCALHOST && !host.ends_with(".localhost") {
            return Err(format!(
                "{text} names {host}, which is not localhost and does not end in .localhost; only those names are \
                 accepted, because a browser sends them only to this machine, so no other site can use them to reach \
                 the web app"
            ));
        }
        let default = if secure { 443 } else { 80 };
        Ok(NamedOrigin {
            secure,
            host: host.to_owned(),
            port: port.filter(|port| *port != default),
        })
    }

    /// What a browser sends as `Host` for this origin: the host, and the port when it is not the scheme's own.
    pub fn authority(&self) -> String {
        match self.port {
            Some(port) => format!("{}:{port}", self.host),
            None => self.host.clone(),
        }
    }

    /// The address of the web app at this origin, which `quadratique ui` links to.
    pub fn url(&self) -> String {
        format!("{self}/")
    }
}

/// What a browser sends as `Origin`: `http://quadratique.localhost`.
impl fmt::Display for NamedOrigin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scheme = if self.secure { "https" } else { "http" };
        write!(formatter, "{scheme}://{}", self.authority())
    }
}

/// Labels of letters, digits and `-`, separated by `.`, none empty and none starting or ending with `-`.
fn is_host_name(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= HOST_LIMIT
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

/// A setting that cannot change while another is on.
#[derive(Debug, thiserror::Error)]
pub enum SettingError {
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// The home's named origin, or nothing. A file that does not hold a valid one is said in the log and counts as none.
pub fn named_origin(home: &Prepared) -> Option<NamedOrigin> {
    let text = address::read_small(&home.origin(), ORIGIN_FILE_LIMIT)?;
    NamedOrigin::parse(&text)
        .inspect_err(|why| {
            eprintln!(
                "quadratique server: {} is not used: {why}",
                home.origin().display()
            );
        })
        .ok()
}

/// Keeps `origin` for the next start of the server, or forgets it. Strict mode gives the web app a new address at each
/// start, which a proxy cannot follow, so the two are never on together.
pub fn set_named_origin(home: &Prepared, origin: Option<&NamedOrigin>) -> Result<(), SettingError> {
    let Some(origin) = origin else {
        return Ok(address::remove(&home.origin())?);
    };
    if address::strict(home) {
        return Err(SettingError::Refused(
            "strict mode is on: it gives the web app a new address at each start, which a proxy cannot follow; run \
             `quadratique server strict off` first"
                .to_owned(),
        ));
    }
    home::write_atomically(&home.origin(), format!("{origin}\n").as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::NamedOrigin;

    fn parsed(text: &str) -> NamedOrigin {
        NamedOrigin::parse(text).unwrap_or_else(|why| panic!("{text} is refused: {why}"))
    }

    #[test]
    fn an_origin_under_localhost_is_kept_as_a_browser_sends_it() {
        for (text, origin, authority) in [
            (
                "http://quadratique.localhost",
                "http://quadratique.localhost",
                "quadratique.localhost",
            ),
            (
                "http://quadratique.localhost/",
                "http://quadratique.localhost",
                "quadratique.localhost",
            ),
            (
                "HTTP://Quadratique.LOCALHOST",
                "http://quadratique.localhost",
                "quadratique.localhost",
            ),
            ("https://q.localhost", "https://q.localhost", "q.localhost"),
            (
                "http://localhost:8080",
                "http://localhost:8080",
                "localhost:8080",
            ),
            (
                "http://a.b-c.localhost:80",
                "http://a.b-c.localhost",
                "a.b-c.localhost",
            ),
            (
                "https://q.localhost:443/",
                "https://q.localhost",
                "q.localhost",
            ),
            (
                "https://q.localhost:80",
                "https://q.localhost:80",
                "q.localhost:80",
            ),
            (
                "  http://q.localhost\n",
                "http://q.localhost",
                "q.localhost",
            ),
        ] {
            let named = parsed(text);
            assert_eq!(named.to_string(), origin, "{text}");
            assert_eq!(named.authority(), authority, "{text}");
            assert_eq!(named.url(), format!("{origin}/"), "{text}");
        }
    }

    #[test]
    fn anything_else_is_refused_with_words_that_say_why() {
        for (text, why) in [
            (
                "quadratique.localhost",
                "does not start with http:// or https://",
            ),
            (
                "ftp://q.localhost",
                "does not start with http:// or https://",
            ),
            (
                "http://quadratique.example",
                "is not localhost and does not end in .localhost",
            ),
            (
                "http://localhost.example",
                "is not localhost and does not end in .localhost",
            ),
            (
                "http://evillocalhost",
                "is not localhost and does not end in .localhost",
            ),
            (
                "http://127.0.0.1:4100",
                "is not localhost and does not end in .localhost",
            ),
            ("http://[::1]:4100", "does not name a host"),
            ("http://", "does not name a host"),
            ("http://.localhost", "does not name a host"),
            ("http://q..localhost", "does not name a host"),
            ("http://-q.localhost", "does not name a host"),
            ("http://q_q.localhost", "does not name a host"),
            ("http://q.localhost/app", "has a path"),
            ("http://q.localhost//", "has a path"),
            ("http://q.localhost/?a=1", "has a query"),
            ("http://q.localhost/#x", "has a fragment"),
            ("http://me@q.localhost", "has a user name"),
            ("http://me:secret@q.localhost", "has a user name"),
            ("http://q.localhost:0", "has a port (0)"),
            ("http://q.localhost:65536", "has a port (65536)"),
            ("http://q.localhost:", "has a port ()"),
            ("http://q.localhost:+80", "has a port (+80)"),
        ] {
            let refused = NamedOrigin::parse(text).expect_err(text);
            assert!(refused.contains(why), "{text}: {refused}");
        }
    }
}
