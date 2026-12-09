#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForgeKind {
    GitHub,
    GitLab,
    Forgejo,
    Bitbucket,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanonicalRemote {
    pub forge: ForgeKind,
    pub host: String,
    pub path: String,
    pub url: String,
}

const MAX_REMOTE_URL: usize = 512;
const MAX_HOST_LEN: usize = 253;
const MAX_LABEL_LEN: usize = 63;

impl CanonicalRemote {
    pub fn pull_request_url(&self, branch: &str, default_branch: &str) -> String {
        let escaped = encode_path(branch);
        match self.forge {
            ForgeKind::GitHub => format!("{}/pull/{escaped}", self.url),
            ForgeKind::GitLab => format!("{}/-/tree/{escaped}", self.url),
            ForgeKind::Forgejo => {
                let base = encode_path(default_branch);
                format!("{}/compare/{base}...{escaped}", self.url)
            }
            ForgeKind::Bitbucket => format!("{}/branch/{escaped}", self.url),
        }
    }

    pub fn commit_url(&self, git_commit: &str) -> String {
        match self.forge {
            ForgeKind::GitHub | ForgeKind::Forgejo => format!("{}/commit/{git_commit}", self.url),
            ForgeKind::GitLab => format!("{}/-/commit/{git_commit}", self.url),
            ForgeKind::Bitbucket => format!("{}/commits/{git_commit}", self.url),
        }
    }

    pub fn work_links(
        &self,
        default_branch: &str,
        pull_request_branch: Option<&str>,
        commits: &[String],
    ) -> crate::app::ports::GitWorkLinks {
        crate::app::ports::GitWorkLinks {
            pull_request: pull_request_branch
                .map(|branch| self.pull_request_url(branch, default_branch)),
            commit_urls: commits
                .iter()
                .map(|commit| (commit.clone(), self.commit_url(commit)))
                .collect(),
        }
    }
}

pub fn normalize_remote(url: &str) -> Option<String> {
    parse_remote(url).map(|remote| remote.url)
}

pub fn parse_remote(url: &str) -> Option<CanonicalRemote> {
    let url = url.trim();
    if url.is_empty()
        || url.contains(['?', '#', '\\', '\0'])
        || url.chars().any(char::is_whitespace)
    {
        return None;
    }
    let (is_http, authority, raw_path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            let scheme = scheme.to_ascii_lowercase();
            let is_http = match scheme.as_str() {
                "https" | "http" => true,
                "ssh" | "git" | "git+ssh" | "ssh+git" => false,
                _ => return None,
            };
            let (authority, path) = rest.split_once('/')?;
            (is_http, authority, path)
        }
        None => {
            let first = url.as_bytes().first().copied()?;
            if first.is_ascii_alphabetic() && url.as_bytes().get(1) == Some(&b':') {
                return None;
            }
            let (authority, path) = url.split_once(':')?;
            if authority.is_empty() || authority.contains('/') {
                return None;
            }
            (false, authority, path)
        }
    };
    let host_and_port = authority.rsplit_once('@').map_or(authority, |(_, hp)| hp);
    let (raw_host, raw_port) = match host_and_port.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (host_and_port, None),
    };
    let host = raw_host.to_ascii_lowercase();
    if !is_valid_host(&host) {
        return None;
    }
    let port_suffix = match raw_port {
        Some(port) => {
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let port_num: u16 = port.parse().ok().filter(|&p| p > 0)?;
            if is_http && port_num != 80 && port_num != 443 {
                format!(":{port_num}")
            } else {
                String::new()
            }
        }
        None => String::new(),
    };
    let trimmed = raw_path.trim_matches('/');
    let trimmed = trimmed.strip_suffix(".git").unwrap_or(trimmed);
    if trimmed.is_empty() {
        return None;
    }
    let segments: Vec<&str> = trimmed.split('/').collect();
    if segments.iter().any(|segment| !is_segment(segment)) {
        return None;
    }
    let forge = classify_forge(&host);
    let valid_depth = match forge {
        ForgeKind::GitHub | ForgeKind::Bitbucket => segments.len() == 2,
        ForgeKind::GitLab | ForgeKind::Forgejo => (2..=20).contains(&segments.len()),
    };
    if !valid_depth {
        return None;
    }
    let path = segments.join("/");
    let url = format!("https://{host}{port_suffix}/{path}");
    if url.len() > MAX_REMOTE_URL {
        return None;
    }
    Some(CanonicalRemote {
        forge,
        host,
        path,
        url,
    })
}

pub fn apply_instead_of(url: &str, rewrites: &[(String, String)]) -> String {
    let mut best: Option<(&str, &str)> = None;
    for (prefix, replacement) in rewrites {
        if url.starts_with(prefix.as_str())
            && best.is_none_or(|(current, _)| prefix.len() > current.len())
        {
            best = Some((prefix.as_str(), replacement.as_str()));
        }
    }
    match best {
        Some((prefix, replacement)) => format!("{replacement}{}", &url[prefix.len()..]),
        None => url.to_owned(),
    }
}

fn classify_forge(host: &str) -> ForgeKind {
    if host == "github.com" {
        ForgeKind::GitHub
    } else if host == "bitbucket.org" {
        ForgeKind::Bitbucket
    } else if host == "gitlab.com" || host.starts_with("gitlab.") {
        ForgeKind::GitLab
    } else {
        ForgeKind::Forgejo
    }
}

fn is_valid_host(host: &str) -> bool {
    if host.is_empty() || host.len() > MAX_HOST_LEN || !host.contains('.') {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= MAX_LABEL_LEN
            && label
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphanumeric())
            && label
                .bytes()
                .last()
                .is_some_and(|b| b.is_ascii_alphanumeric())
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

fn is_segment(text: &str) -> bool {
    !text.is_empty()
        && text != "."
        && text != ".."
        && text != "-"
        && text
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "-_.".contains(character))
}

fn encode_path(branch: &str) -> String {
    let mut path = String::with_capacity(branch.len());
    for byte in branch.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            path.push(char::from(byte));
        } else {
            path.push_str(&format!("%{byte:02X}"));
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::{ForgeKind, apply_instead_of, normalize_remote, parse_remote};

    #[test]
    fn normalizes_github_gitlab_subgroups_forgejo_gitea_and_bitbucket() {
        let gh = parse_remote("git@GitHub.com:Owner/Repo.git").expect("github");
        assert_eq!(gh.forge, ForgeKind::GitHub);
        assert_eq!(gh.url, "https://github.com/Owner/Repo");
        assert_eq!(
            gh.pull_request_url("feature/x #1", "main"),
            "https://github.com/Owner/Repo/pull/feature/x%20%231"
        );
        assert_eq!(
            gh.commit_url("abc"),
            "https://github.com/Owner/Repo/commit/abc"
        );

        let gl = parse_remote("ssh://git@gitlab.com:22/Group/Sub/Deep/Repo.git").expect("gitlab");
        assert_eq!(gl.forge, ForgeKind::GitLab);
        assert_eq!(gl.url, "https://gitlab.com/Group/Sub/Deep/Repo");
        assert_eq!(
            gl.pull_request_url("feat", "main"),
            "https://gitlab.com/Group/Sub/Deep/Repo/-/tree/feat"
        );
        assert_eq!(
            gl.commit_url("abc"),
            "https://gitlab.com/Group/Sub/Deep/Repo/-/commit/abc"
        );

        let cb = parse_remote("git@codeberg.org:Org/Tool.git").expect("forgejo");
        assert_eq!(cb.forge, ForgeKind::Forgejo);
        assert_eq!(cb.url, "https://codeberg.org/Org/Tool");
        assert_eq!(
            cb.pull_request_url("feat", "main"),
            "https://codeberg.org/Org/Tool/compare/main...feat"
        );
        assert_eq!(
            cb.commit_url("abc"),
            "https://codeberg.org/Org/Tool/commit/abc"
        );

        let bb = parse_remote("https://user:pass@bitbucket.org/Team/App.git").expect("bitbucket");
        assert_eq!(bb.forge, ForgeKind::Bitbucket);
        assert_eq!(bb.url, "https://bitbucket.org/Team/App");
        assert_eq!(
            bb.pull_request_url("feat", "main"),
            "https://bitbucket.org/Team/App/branch/feat"
        );
        assert_eq!(
            bb.commit_url("abc"),
            "https://bitbucket.org/Team/App/commits/abc"
        );
    }

    #[test]
    fn rejects_local_paths_tokens_in_query_and_invalid_depths() {
        for url in [
            "/home/heb/GitHub/quadratique",
            "../quadratique.git",
            "file:///home/heb/GitHub/quadratique",
            "C:/repositories/quadratique",
            "https://user:pa/ss@github.com/Owner/Repo.git",
            "https://github.com/Owner/Repo.git?token=secret",
            "https://github.com/Owner/Repo.git#fragment",
            "https://github.com/Owner/Repo/pull/7",
            "https://bitbucket.org/Team/Repo/src/main",
            "https://gitlab.com/Group/Repo/-/merge_requests/1",
            "https://github.com/Owner/../Repo",
            "https://localhost/owner/repo",
            "",
        ] {
            assert_eq!(normalize_remote(url), None, "{url}");
        }
    }

    #[test]
    fn instead_of_prefers_longest_matching_prefix() {
        let rewrites = vec![
            ("gh:".into(), "https://github.com/".into()),
            (
                "gh:org/".into(),
                "ssh://git@gitlab.example.com:2222/org/".into(),
            ),
        ];
        let rewritten = apply_instead_of("gh:org/sub/repo.git", &rewrites);
        assert_eq!(
            normalize_remote(&rewritten).as_deref(),
            Some("https://gitlab.example.com/org/sub/repo")
        );
    }
}
