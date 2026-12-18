pub use quadratique_core::git::remote::{
    CanonicalRemote, ForgeKind, normalize_remote, parse_remote,
};

use super::repository::Repository;

const DEFAULT_REMOTE: &str = "origin";

pub async fn canonical_remote(
    repository: &Repository,
    default_branch: &str,
) -> Option<CanonicalRemote> {
    let remote = remote_of(repository, default_branch).await;
    let url = repository
        .line(&["remote", "get-url", "--end-of-options", &remote])
        .await?;
    parse_remote(&url)
}

pub async fn web_address(repository: &Repository, default_branch: &str) -> Option<String> {
    canonical_remote(repository, default_branch)
        .await
        .map(|remote| remote.url)
}

pub async fn github_web_address(repository: &Repository, default_branch: &str) -> Option<String> {
    canonical_remote(repository, default_branch)
        .await
        .filter(|remote| remote.forge == ForgeKind::GitHub)
        .map(|remote| remote.url)
}

pub async fn remote_of(repository: &Repository, default_branch: &str) -> String {
    repository
        .line(&[
            "config",
            "--get",
            &format!("branch.{default_branch}.remote"),
        ])
        .await
        .unwrap_or_else(|| DEFAULT_REMOTE.to_owned())
}

pub async fn remote_branch_of(repository: &Repository, default_branch: &str) -> String {
    repository
        .line(&["config", "--get", &format!("branch.{default_branch}.merge")])
        .await
        .as_deref()
        .and_then(|merge| merge.strip_prefix("refs/heads/"))
        .filter(|branch| !branch.is_empty())
        .map_or_else(|| default_branch.to_owned(), str::to_owned)
}

pub fn pull_request(web_address: &str, branch: &str) -> String {
    match parse_remote(web_address) {
        Some(remote) => remote.pull_request_url(branch, "main"),
        None => format!("{web_address}/pull/{branch}"),
    }
}

pub fn commit(web_address: &str, git_commit: &str) -> String {
    match parse_remote(web_address) {
        Some(remote) => remote.commit_url(git_commit),
        None => format!("{web_address}/commit/{git_commit}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{ForgeKind, parse_remote, pull_request};

    const ADDRESS: &str = "https://github.com/Hebilicious/quadratique";

    fn github_address(url: &str) -> Option<String> {
        parse_remote(url)
            .filter(|remote| remote.forge == ForgeKind::GitHub)
            .map(|remote| remote.url)
    }

    #[test]
    fn https_ssh_and_scp_like_remotes_give_the_same_https_address() {
        for url in [
            "https://github.com/Hebilicious/quadratique.git",
            "https://github.com/Hebilicious/quadratique",
            "https://github.com/Hebilicious/quadratique/",
            "http://github.com/Hebilicious/quadratique.git",
            "ssh://git@github.com/Hebilicious/quadratique.git",
            "ssh://git@github.com:22/Hebilicious/quadratique.git",
            "git+ssh://git@github.com/Hebilicious/quadratique",
            "git@github.com:Hebilicious/quadratique.git",
            "github.com:Hebilicious/quadratique",
            "  git@GitHub.com:Hebilicious/quadratique.git\n",
        ] {
            assert_eq!(github_address(url).as_deref(), Some(ADDRESS), "{url}");
        }
    }

    #[test]
    fn a_user_name_or_a_token_in_the_remote_never_reaches_the_address() {
        for url in [
            "https://made-up-user:ghp_MadeUpToken123@github.com/Hebilicious/quadratique.git",
            "https://ghp_MadeUpToken123@github.com/Hebilicious/quadratique.git",
            "https://x-access-token:p@ss@github.com/Hebilicious/quadratique.git",
            "ssh://deploy:ghp_MadeUpToken123@github.com:22/Hebilicious/quadratique.git",
        ] {
            assert_eq!(github_address(url).as_deref(), Some(ADDRESS), "{url}");
        }
    }

    #[test]
    fn a_token_the_parser_cannot_place_gives_no_address_rather_than_leak() {
        for url in [
            "https://user:pa/ss@github.com/Hebilicious/quadratique.git",
            "https://github.com/Hebilicious/quadratique.git?token=ghp_MadeUpToken123",
            "https://github.com/Hebilicious/quadratique.git#ghp_MadeUpToken123",
        ] {
            assert_eq!(github_address(url), None, "{url}");
        }
    }

    #[test]
    fn other_hosts_local_paths_and_odd_paths_give_no_address() {
        for url in [
            "https://gitlab.com/Hebilicious/quadratique.git",
            "git@codeberg.org:Hebilicious/quadratique.git",
            "https://github.com.evil.example/Hebilicious/quadratique.git",
            "https://evil.example/github.com/quadratique.git",
            "/home/heb/GitHub/quadratique",
            "../quadratique.git",
            "file:///home/heb/GitHub/quadratique",
            "C:/repositories/quadratique",
            "https://github.com/Hebilicious",
            "https://github.com/Hebilicious/quadratique/pull/7",
            "https://github.com/../quadratique",
            "",
        ] {
            assert_eq!(github_address(url), None, "{url}");
        }
    }

    #[test]
    fn a_branch_is_kept_whole_in_the_pull_request_address_with_its_other_characters_escaped() {
        assert_eq!(
            pull_request(ADDRESS, "feature/QUA-24 links#1"),
            format!("{ADDRESS}/pull/feature/QUA-24%20links%231")
        );
    }
}
