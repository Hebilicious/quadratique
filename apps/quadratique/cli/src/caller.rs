use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use acid_cat_core::http::HttpClient;
use acid_cat_core::{CallFailure, Kind, Outcome};
use quadratique_server::app::{
    ACTOR_HEADER, BRANCH_HEADER, HEAD_HEADER, MACHINE_HEADER, REMOTE_HEADER, REPOSITORY_HEADER,
    WORKTREE_HEADER, encode_header,
};
use quadratique_server::domain::{Actor, ActorError, Binding, Caller, WorkingCopy};
use quadratique_server::git::remote::normalize_remote;
use quadratique_server::git::{default_branch, environment};
use serde_json::Value;

use crate::background::Endpoint;
use crate::config::{self, RemoteWorkspace};

pub fn detect(binding: Binding) -> Result<Caller, ActorError> {
    match std::env::current_dir() {
        Ok(directory) => detect_in(binding, &directory),
        Err(_) => caller(binding, WorkingCopy::default()),
    }
}

pub fn detect_in(binding: Binding, directory: &Path) -> Result<Caller, ActorError> {
    caller(binding, working_copy(directory))
}

fn caller(binding: Binding, working_copy: WorkingCopy) -> Result<Caller, ActorError> {
    let env: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    let login = ["USER", "LOGNAME"]
        .iter()
        .find_map(|name| env.get(*name).filter(|value| !value.is_empty()))
        .cloned();
    let actor = Actor::detect(
        &env,
        binding,
        working_copy.worktree.as_deref(),
        login.as_deref(),
    )?;
    Ok(Caller {
        actor,
        working_copy,
    })
}

/// A claim that names a worktree acts from it: sent as the caller found there, naming the worktree as git
/// prints it, or as given when git finds none, which the server then refuses.
pub fn claim_from(binding: Binding, named: &str) -> Result<(Caller, String), ActorError> {
    let caller = detect_in(binding, Path::new(named))?;
    let worktree = caller
        .working_copy
        .worktree
        .clone()
        .unwrap_or_else(|| named.to_owned());
    Ok((caller, worktree))
}

#[derive(Clone, Debug)]
pub enum Target {
    Local(Endpoint),
    Remote(RemoteWorkspace),
}

#[derive(Clone, Debug)]
enum TargetLocation {
    Local(PathBuf),
    Remote(String),
}

pub fn with_machine_id(mut caller: Caller) -> Caller {
    if caller.working_copy.machine.is_none() {
        caller.working_copy.machine = config::ensure_machine_id();
    }
    caller
}

pub struct Client {
    http: HttpClient,
    target: TargetLocation,
}

#[derive(Debug)]
pub struct Lost {
    target: TargetLocation,
}

impl Lost {
    fn said(&self, local_again: &str, remote_again: &str) -> String {
        match &self.target {
            TargetLocation::Local(socket) => format!(
                "The Quadratique server stopped after it was found on {}, before it answered. {local_again}",
                socket.display()
            ),
            TargetLocation::Remote(url) => {
                format!("The Quadratique workspace at {url} did not answer. {remote_again}")
            }
        }
    }

    pub fn for_a_command(&self) -> String {
        let remote = match &self.target {
            TargetLocation::Remote(url) => {
                format!("Check your network connection or run `quadratique login --url {url}`.")
            }
            TargetLocation::Local(_) => String::new(),
        };
        self.said(
            "Run `quadratique server start`, then run the command again.",
            &remote,
        )
    }

    pub fn for_a_tool(&self) -> String {
        let remote = match &self.target {
            TargetLocation::Remote(url) => format!(
                "Ask the human to check their network or run `quadratique login --url {url}`."
            ),
            TargetLocation::Local(_) => String::new(),
        };
        self.said(
            "Call the Quadratique MCP tool `server.start`, then call this tool again.",
            &remote,
        )
    }
}

impl Client {
    /// The provider of the capabilities and events that the command line forwards to the server.
    pub fn http(&self) -> HttpClient {
        self.http.clone()
    }

    pub async fn invoke_or_lost(&self, id: &str, input: &Value) -> Result<Outcome, Lost> {
        let outcome = self.http.invoke(id, input).await;
        match &outcome {
            Outcome::CallFailure(failure) if self.unreachable(failure) => Err(Lost {
                target: self.target.clone(),
            }),
            _ => Ok(outcome),
        }
    }

    /// A call, with a lost server said in a command's words.
    pub async fn invoke(&self, id: &str, input: &Value) -> Outcome {
        self.invoke_or_lost(id, input).await.unwrap_or_else(|lost| {
            Outcome::CallFailure(CallFailure::new(Kind::Unavailable, lost.for_a_command()))
        })
    }

    /// AcidCat's client gives no typed dial error: every failure to connect or to get an answer is this one call
    /// failure, which only the base URL tells from an answer of the server.
    fn unreachable(&self, failure: &CallFailure) -> bool {
        failure.kind == Kind::Unavailable
            && failure.message == format!("The server at {} does not answer.", self.http.base())
    }
}

pub fn client(caller: &Caller, target: &Target) -> Result<Client, String> {
    let actor = serde_json::to_string(&caller.actor).map_err(|error| error.to_string())?;
    let copy = &caller.working_copy;
    let headers = [
        (ACTOR_HEADER, Some(actor)),
        (REPOSITORY_HEADER, copy.repository.clone()),
        (REMOTE_HEADER, copy.remote.clone()),
        (WORKTREE_HEADER, copy.worktree.clone()),
        (BRANCH_HEADER, copy.branch.clone()),
        (HEAD_HEADER, copy.head.clone()),
        (MACHINE_HEADER, copy.machine.clone()),
    ];
    let (client, location) = match target {
        Target::Local(endpoint) => (
            HttpClient::new(&endpoint.base)?.unix_socket(&endpoint.socket),
            TargetLocation::Local(endpoint.socket.clone()),
        ),
        Target::Remote(workspace) => (
            HttpClient::new(&format!("{}/api", workspace.url))?
                .header("Authorization", &format!("Bearer {}", workspace.token))?,
            TargetLocation::Remote(workspace.url.clone()),
        ),
    };
    let http = headers
        .into_iter()
        .filter_map(|(name, value)| Some((name, value?)))
        .try_fold(client, |client, (name, value)| {
            client.header(name, &encode_header(&value))
        })?;
    Ok(Client {
        http,
        target: location,
    })
}

fn working_copy(directory: &Path) -> WorkingCopy {
    let repository = git_in(
        directory,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    let worktree = git_in(
        directory,
        &["rev-parse", "--path-format=absolute", "--show-toplevel"],
    );
    let branch = branch_in(directory);
    let head = branch
        .as_deref()
        .and_then(|branch| branch_tip_in(directory, branch));
    let remote = remote_in(directory, repository.as_deref());
    WorkingCopy {
        repository,
        remote,
        worktree,
        branch,
        head,
        machine: config::read_machine_id(),
        contains: None,
    }
}

fn remote_in(directory: &Path, repository: Option<&str>) -> Option<String> {
    let default = repository
        .and_then(|repo| default_branch::named_by(Path::new(repo)))
        .map(|(branch, _)| branch);
    let tracked = default.as_deref().and_then(|branch| {
        git_in(
            directory,
            &["config", "--get", &format!("branch.{branch}.remote")],
        )
    });
    let remote_name = tracked.as_deref().unwrap_or("origin");
    let url = git_in(
        directory,
        &["remote", "get-url", "--end-of-options", remote_name],
    )?;
    normalize_remote(&url)
}

pub fn branch_tip_in(directory: &Path, branch: &str) -> Option<String> {
    let reference = format!("refs/heads/{branch}^{{commit}}");
    git_in(directory, &["rev-parse", "--verify", "--quiet", &reference])
}

/// The branch checked out in `directory` now; `None` on a detached `HEAD` or outside git.
pub fn branch_in(directory: &Path) -> Option<String> {
    match git_in(directory, &["rev-parse", "--abbrev-ref", "HEAD"]).as_deref() {
        Some("HEAD") => None,
        Some(branch) => Some(branch.to_owned()),
        // `rev-parse --abbrev-ref HEAD` fails on a branch with no commit yet; `symbolic-ref` still names it.
        None => git_in(directory, &["symbolic-ref", "--short", "--quiet", "HEAD"]),
    }
}

fn git_in(directory: &Path, args: &[&str]) -> Option<String> {
    let output = environment::without_trace(&mut Command::new("git"))
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim_end_matches(['\n', '\r']);
    (output.status.success() && !text.is_empty()).then(|| text.to_owned())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use quadratique_server::domain::{Actor, Caller, WorkingCopy};

    /// Reads AcidCat's own failure for a socket where no server listens: if its words change, a lost server would no
    /// longer be told from an answer, and this test fails.
    #[tokio::test]
    async fn a_call_to_a_socket_where_no_server_listens_is_a_lost_server_named_by_its_socket() {
        let folder = tempfile::tempdir().expect("a folder");
        let socket = folder.path().join("server.sock");
        let endpoint = Endpoint {
            base: quadratique_server::server::base_over_socket(),
            socket: socket.clone(),
        };
        let caller = Caller {
            actor: Actor::human(Some("tester")),
            working_copy: WorkingCopy::default(),
        };
        let client = client(&caller, &Target::Local(endpoint)).expect("a client");

        let lost = client
            .invoke_or_lost("issue.ready", &serde_json::json!({}))
            .await
            .expect_err("no server answers");

        assert_eq!(
            lost.for_a_command(),
            format!(
                "The Quadratique server stopped after it was found on {}, before it answered. Run `quadratique server start`, then run the command again.",
                socket.display()
            )
        );
    }
}
