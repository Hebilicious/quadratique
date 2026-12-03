//! The address a browser uses to reach the web app through a reverse proxy, such as `http://quadratique.localhost`.
//! `quadratique server start --ui <port> --origin <origin>` gives it; the web app then also answers a request whose
//! `Host` and `Origin` name it, and its pairing links use it. Any name is accepted: the browser's token protects the
//! data. docs/decisions/0005-explicit-start-and-a-proxy-origin.md.

use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

/// The longest host name DNS allows; a browser refuses a longer one.
const HOST_LIMIT: usize = 253;
const EXAMPLE: &str = "give an origin such as http://quadratique.localhost";

/// `http` or `https`, a host, and a port when it is not the scheme's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyOrigin {
    secure: bool,
    host: String,
    port: Option<u16>,
}

impl ProxyOrigin {
    /// Reads an origin as a person writes it. The scheme and the host are case-insensitive, one `/` may end it, and a
    /// port that is the scheme's own is dropped, as a browser drops it from `Host` and `Origin`.
    pub fn parse(text: &str) -> Result<ProxyOrigin, String> {
        let text = text.trim();
        let lower = text.to_ascii_lowercase();
        let (secure, rest) = if let Some(rest) = lower.strip_prefix("http://") {
            (false, rest)
        } else if let Some(rest) = lower.strip_prefix("https://") {
            (true, rest)
        } else {
            return Err(format!(
                "the origin {text} does not start with http:// or https://; {EXAMPLE}"
            ));
        };
        let refusal = |why: &str| {
            Err(format!(
                "the origin {text} {why}; an origin is only a scheme, a host and a port: {EXAMPLE}"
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
        let (host, port) = split_port(authority);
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
        if !is_host(host) {
            return refusal(
                "does not name a host: a host is a name of letters, digits and '-' in parts separated by '.', an \
                 IPv4 address, or an IPv6 address in brackets",
            );
        }
        let default = if secure { 443 } else { 80 };
        Ok(ProxyOrigin {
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

    /// The address of the web app at this origin, which the pairing links use.
    pub fn url(&self) -> String {
        format!("{self}/")
    }
}

/// What a browser sends as `Origin`: `http://quadratique.localhost`.
impl fmt::Display for ProxyOrigin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scheme = if self.secure { "https" } else { "http" };
        write!(formatter, "{scheme}://{}", self.authority())
    }
}

/// The host and the port of an authority; the colons inside an IPv6 address in brackets are not a port's.
fn split_port(authority: &str) -> (&str, Option<&str>) {
    if authority.starts_with('[') {
        return match authority.find(']') {
            Some(end) => match &authority[end + 1..] {
                "" => (authority, None),
                rest => match rest.strip_prefix(':') {
                    Some(port) => (&authority[..=end], Some(port)),
                    None => (authority, None),
                },
            },
            None => (authority, None),
        };
    }
    match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    }
}

/// A name of labels of letters, digits and `-`, separated by `.`, none empty and none starting or ending with `-`; an
/// IPv4 address; or an IPv6 address in brackets.
fn is_host(host: &str) -> bool {
    if let Some(inside) = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        return inside.parse::<Ipv6Addr>().is_ok();
    }
    if host
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return host.parse::<Ipv4Addr>().is_ok();
    }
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

#[cfg(test)]
mod tests {
    use super::ProxyOrigin;

    fn parsed(text: &str) -> ProxyOrigin {
        ProxyOrigin::parse(text).unwrap_or_else(|why| panic!("{text} is refused: {why}"))
    }

    #[test]
    fn an_origin_is_kept_as_a_browser_sends_it() {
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
            ("https://q.example", "https://q.example", "q.example"),
            (
                "http://localhost:8080",
                "http://localhost:8080",
                "localhost:8080",
            ),
            ("http://a.b-c.lan:80", "http://a.b-c.lan", "a.b-c.lan"),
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
            ("http://myhost", "http://myhost", "myhost"),
            (
                "http://192.168.1.4:4000",
                "http://192.168.1.4:4000",
                "192.168.1.4:4000",
            ),
            ("http://[::1]:4000", "http://[::1]:4000", "[::1]:4000"),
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
            ("http://", "does not name a host"),
            ("http://.localhost", "does not name a host"),
            ("http://q..localhost", "does not name a host"),
            ("http://-q.localhost", "does not name a host"),
            ("http://q_q.localhost", "does not name a host"),
            ("http://999.1.1.1", "does not name a host"),
            ("http://[nonsense]", "does not name a host"),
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
            let refused = ProxyOrigin::parse(text).expect_err(text);
            assert!(refused.contains(why), "{text}: {refused}");
        }
    }
}
