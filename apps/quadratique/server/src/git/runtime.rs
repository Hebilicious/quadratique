use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{LazyLock, Mutex, PoisonError};

use futures::future::BoxFuture;
use quadratique_core::app::{AdvanceGitError, DeployedCommitHistory, GitRuntime, GitWorkLinks};

use super::default_branch::named_by;
use super::remote;
use super::repository::{GIT_LIMIT, GitError, Repository};
use super::watcher::{LookFailed, Looks};

static CHECKS: LazyLock<Mutex<BTreeMap<String, usize>>> = LazyLock::new(Mutex::default);

#[doc(hidden)]
pub fn branch_checks_in(repository: &str) -> usize {
    CHECKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(repository)
        .copied()
        .unwrap_or(0)
}

fn counted(repository: &str) {
    *CHECKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(repository.to_owned())
        .or_default() += 1;
}

#[derive(Clone, Default)]
pub struct LocalGitRuntime {
    looks: Option<Looks>,
}

impl LocalGitRuntime {
    pub fn without_watcher() -> Self {
        Self { looks: None }
    }

    pub fn watching(looks: Looks) -> Self {
        Self { looks: Some(looks) }
    }
}

impl GitRuntime for LocalGitRuntime {
    fn default_branch(&self, repository: &str) -> Option<String> {
        named_by(Path::new(repository)).map(|(branch, _)| branch)
    }

    fn canonical_remote<'a>(
        &'a self,
        repository: &'a str,
        default_branch: &'a str,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(async move {
            let git = Repository::at(repository, GIT_LIMIT);
            remote::web_address(&git, default_branch).await
        })
    }

    fn branch_tip<'a>(
        &'a self,
        repository: &'a str,
        branch: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, String>> {
        Box::pin(async move {
            Repository::at(repository, GIT_LIMIT)
                .tip(branch)
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn contained_branches<'a>(
        &'a self,
        repository: &'a str,
        branch: &'a str,
        bases: &'a [String],
    ) -> BoxFuture<'a, Result<BTreeSet<String>, String>> {
        Box::pin(async move {
            let git = Repository::at(repository, GIT_LIMIT);
            counted(repository);
            let Ok(tips) = git.branch_tips().await else {
                return Ok(BTreeSet::new());
            };
            let Some(caller_tip) = tips.get(branch) else {
                return Ok(BTreeSet::new());
            };
            let mut contained = BTreeSet::new();
            for base in bases {
                let Some(base_tip) = tips.get(base) else {
                    continue;
                };
                let descends = base_tip == caller_tip || {
                    counted(repository);
                    git.reaches(base_tip, caller_tip).await.unwrap_or(false)
                };
                if descends {
                    contained.insert(base.clone());
                }
            }
            Ok(contained)
        })
    }

    fn confirm_deployed<'a>(
        &'a self,
        project_key: &'a str,
        commit: &'a str,
        _candidates: &'a BTreeSet<String>,
    ) -> BoxFuture<'a, Result<DeployedCommitHistory, AdvanceGitError>> {
        Box::pin(async move {
            let looks = self.looks.as_ref().ok_or(AdvanceGitError::NoWatcher)?;
            let confirmed = looks
                .confirm(project_key)
                .await
                .map_err(|failed| AdvanceGitError::ScanFailed(failed.to_string()))?;
            let git = Repository::at(&confirmed.repository, GIT_LIMIT);
            let git_failed =
                |error: GitError| AdvanceGitError::ScanFailed(LookFailed::from(error).to_string());
            if git.commit_of(commit).await.map_err(git_failed)?.as_deref() != Some(commit) {
                return Err(AdvanceGitError::NotInRepository {
                    commit: commit.to_owned(),
                });
            }
            let mut on_default_branch = false;
            for tip in confirmed.tips.local.iter().chain(&confirmed.tips.upstream) {
                if git.is_ancestor(commit, tip).await.map_err(git_failed)? {
                    on_default_branch = true;
                    break;
                }
            }
            if !on_default_branch {
                return Err(AdvanceGitError::NotOnDefaultBranch {
                    commit: commit.to_owned(),
                });
            }
            let reachable = git.reachable_from(commit).await.map_err(git_failed)?;
            Ok(DeployedCommitHistory {
                binding: confirmed.repository,
                default_branch: confirmed.default_branch,
                reachable,
            })
        })
    }

    fn work_links<'a>(
        &'a self,
        repository: &'a str,
        remote: Option<&'a str>,
        default_branch: &'a str,
        pull_request_branch: Option<&'a str>,
        commits: &'a [String],
    ) -> BoxFuture<'a, GitWorkLinks> {
        Box::pin(async move {
            if pull_request_branch.is_none() && commits.is_empty() {
                return GitWorkLinks::default();
            }
            let git = Repository::at(repository, GIT_LIMIT);
            let canonical = match remote.and_then(remote::parse_remote) {
                Some(canonical) => canonical,
                None => match remote::canonical_remote(&git, default_branch).await {
                    Some(canonical) => canonical,
                    None => return GitWorkLinks::default(),
                },
            };
            let present: Vec<String> = if commits.is_empty() {
                Vec::new()
            } else {
                git.present(commits).await.into_iter().collect()
            };
            canonical.work_links(default_branch, pull_request_branch, &present)
        })
    }

    fn has_watcher(&self) -> bool {
        self.looks.is_some()
    }

    fn look_project<'a>(&'a self, project_key: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(looks) = &self.looks {
                looks.project(project_key).await;
            }
        })
    }
}
