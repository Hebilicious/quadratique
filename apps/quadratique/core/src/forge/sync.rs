use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use futures::future::BoxFuture;
use futures::lock::Mutex as AsyncMutex;
use jiff::Timestamp;
use serde::Serialize;

use super::api::{ForgeApi, ForgeCredentials, ForgeHttpClient};
use super::webhook::{
    ForgeEvent, ForgeWebhookSecrets, MergedPullRequest, WebhookDeliveryResult, WebhookError,
    delete_webhook_delivery, is_zero_sha, record_webhook_delivery, verify_and_parse,
};
use super::{ForgeCommit, ForgeError};
use crate::app::{
    AdvanceGitError, DeployedCommitHistory, GitRuntime, checks,
    landings::{self, Watched},
};
use crate::git::checks::Verdict;
use crate::git::ids;
use crate::git::remote::{CanonicalRemote, parse_remote};
use crate::git::watch::{self, Candidate, Landed, Place};
use crate::store::{AsOf, ClaimedWork, GitWatch, GitWork, Kind, Store, StoreError};

const MAX_ANCESTRY_CACHE: usize = 2048;
const MAX_TRACKED_BRANCHES: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconcileReport {
    pub projects: usize,
    pub reconciled: usize,
    pub errors: Vec<String>,
}

pub struct ForgeService {
    store: Store,
    api: ForgeApi,
    secrets: ForgeWebhookSecrets,
    tree_cache: Mutex<HashMap<(String, String), bool>>,
    ancestry_cache: Mutex<HashMap<(String, String, String), bool>>,
    base_tips: Mutex<HashMap<(String, String), String>>,
    project_locks: Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
}

impl ForgeService {
    pub fn new(
        store: Store,
        http: Arc<dyn ForgeHttpClient>,
        credentials: ForgeCredentials,
        secrets: ForgeWebhookSecrets,
    ) -> Self {
        Self {
            store,
            api: ForgeApi::new(http, credentials),
            secrets,
            tree_cache: Mutex::new(HashMap::new()),
            ancestry_cache: Mutex::new(HashMap::new()),
            base_tips: Mutex::new(HashMap::new()),
            project_locks: Mutex::new(HashMap::new()),
        }
    }

    pub fn clear_caches(&self) {
        self.tree_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.ancestry_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.base_tips
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    pub fn runtime(self: &Arc<Self>) -> Arc<ForgeGitRuntime> {
        Arc::new(ForgeGitRuntime {
            service: Arc::clone(self),
        })
    }

    fn project_lock(&self, key: &str) -> Arc<AsyncMutex<()>> {
        let mut guard = self
            .project_locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Arc::clone(
            guard
                .entry(key.to_owned())
                .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
        )
    }

    async fn watched_project(&self, project_key: &str) -> Result<Option<Watched>, String> {
        let watched = landings::watched_remote(&self.store)
            .await
            .map_err(|e| format!("{e:?}"))?;
        Ok(watched.into_iter().find(|p| p.key == project_key))
    }

    pub async fn handle_webhook(
        &self,
        forge: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<WebhookDeliveryResult, WebhookError> {
        let verified = verify_and_parse(forge, &self.secrets, headers, body)?;
        let forge_tag = verified.forge_tag.to_owned();
        let delivery_id = verified.delivery_id.clone();
        let now = Timestamp::now();
        let fresh = self
            .store
            .unversioned_write({
                let forge_tag = forge_tag.clone();
                let delivery_id = delivery_id.clone();
                move |db| record_webhook_delivery(db, &forge_tag, &delivery_id, now)
            })
            .await
            .map_err(|e| WebhookError::Internal(e.to_string()))?;
        if !fresh {
            return Ok(WebhookDeliveryResult {
                delivery_id: verified.delivery_id,
                duplicate: true,
                project: None,
                landed_commits: 0,
                checks_evaluated: false,
            });
        }

        match self.process_webhook_events(verified.events).await {
            Ok((matched_project, landed_commits, checks_evaluated)) => Ok(WebhookDeliveryResult {
                delivery_id: verified.delivery_id,
                duplicate: false,
                project: matched_project,
                landed_commits,
                checks_evaluated,
            }),
            Err(err) => {
                let _ = self
                    .store
                    .unversioned_write(move |db| {
                        delete_webhook_delivery(db, &forge_tag, &delivery_id)
                    })
                    .await;
                Err(err)
            }
        }
    }

    async fn process_webhook_events(
        &self,
        events: Vec<ForgeEvent>,
    ) -> Result<(Option<String>, usize, bool), WebhookError> {
        let mut watched: Option<Vec<Watched>> = None;
        let mut matched_project = None;
        let mut landed_commits = 0;
        let mut checks_evaluated = false;

        for event in events {
            let Some(event_remote) = event_remote(&event).map(str::to_owned) else {
                continue;
            };
            let current_watched = match watched.take() {
                Some(list) => list,
                None => landings::watched_remote(&self.store)
                    .await
                    .map_err(|e| WebhookError::Internal(format!("{e:?}")))?,
            };
            let Some(project_key) = current_watched
                .iter()
                .find(|p| p.repository == event_remote)
                .map(|p| p.key.clone())
            else {
                watched = Some(current_watched);
                continue;
            };

            let lock = self.project_lock(&project_key);
            let _guard = lock.lock().await;
            let Some(project) = self
                .watched_project(&project_key)
                .await
                .map_err(WebhookError::Internal)?
                .filter(|p| p.repository == event_remote)
            else {
                continue;
            };
            let Some(canonical) = parse_remote(&project.repository) else {
                continue;
            };
            matched_project = Some(project.key.clone());

            let run_checks = match event {
                ForgeEvent::Ignored => false,
                ForgeEvent::Push {
                    branch,
                    before,
                    after,
                    commits,
                    truncated,
                    deleted,
                    ..
                } => {
                    if branch == project.default_branch {
                        if !deleted {
                            landed_commits += self
                                .handle_default_push(
                                    &project,
                                    &canonical,
                                    before.as_deref(),
                                    &after,
                                    commits,
                                    truncated,
                                )
                                .await
                                .map_err(WebhookError::Internal)?;
                            true
                        } else {
                            false
                        }
                    } else {
                        self.update_branch_work(&project, &canonical, &branch, &after, deleted)
                            .await
                            .map_err(WebhookError::Internal)?;
                        false
                    }
                }
                ForgeEvent::PullRequestMerged(pr) => {
                    if pr.base_branch != project.default_branch {
                        continue;
                    }
                    landed_commits += self
                        .handle_pr_merged(&project, &canonical, &pr)
                        .await
                        .map_err(WebhookError::Internal)?;
                    true
                }
                ForgeEvent::CheckUpdated { .. } => true,
            };
            if run_checks {
                checks_evaluated |= self
                    .evaluate_checks_for_project(&project, &canonical)
                    .await
                    .map_err(WebhookError::Internal)?;
            }
        }

        Ok((matched_project, landed_commits, checks_evaluated))
    }

    pub async fn reconcile_all(&self) -> Result<ReconcileReport, String> {
        let watched = landings::watched_remote(&self.store)
            .await
            .map_err(|e| format!("{e:?}"))?;
        let mut report = ReconcileReport {
            projects: watched.len(),
            reconciled: 0,
            errors: Vec::new(),
        };
        for project in watched {
            match self.reconcile_project(&project).await {
                Ok(()) => report.reconciled += 1,
                Err(err) => report.errors.push(format!("{}: {err}", project.key)),
            }
        }
        Ok(report)
    }

    pub async fn reconcile_project(&self, project: &Watched) -> Result<(), String> {
        let lock = self.project_lock(&project.key);
        let _guard = lock.lock().await;
        let Some(project) = self.watched_project(&project.key).await? else {
            return Ok(());
        };
        let canonical = parse_remote(&project.repository)
            .ok_or_else(|| format!("invalid remote {}", project.repository))?;
        let Some(head_sha) = self
            .api
            .default_branch_head(&canonical, &project.default_branch)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(());
        };
        match known_watch(&project) {
            None => {
                let watch = fresh_watch(&project, head_sha, Vec::new());
                landings::save(&self.store, &project, watch)
                    .await
                    .map_err(|e| format!("{e:?}"))?;
            }
            Some(known) if !known.tip.eq_ignore_ascii_case(&head_sha) => {
                let commits = self
                    .api
                    .commits_between(&canonical, &known.tip, &head_sha)
                    .await
                    .map_err(|e| e.to_string())?;
                self.settle_default_commits(
                    &project,
                    &canonical,
                    &head_sha,
                    known.work.clone(),
                    commits,
                )
                .await?;
            }
            Some(_) => {}
        }
        self.evaluate_checks_for_project(&project, &canonical)
            .await?;
        Ok(())
    }

    async fn handle_default_push(
        &self,
        project: &Watched,
        canonical: &CanonicalRemote,
        before: Option<&str>,
        after: &str,
        payload_commits: Vec<ForgeCommit>,
        truncated: bool,
    ) -> Result<usize, String> {
        let known = known_watch(project);
        if let Some(k) = known {
            if k.tip.eq_ignore_ascii_case(after) {
                return Ok(0);
            }
            if !before.is_some_and(|b| b.eq_ignore_ascii_case(&k.tip)) {
                let late_check = self
                    .api
                    .is_ancestor(canonical, after, &k.tip)
                    .await
                    .map_err(|e| e.to_string())?;
                if late_check.found && late_check.is_ancestor {
                    return Ok(0);
                }
            }
        }
        let known_work = known.map_or_else(Vec::new, |k| k.work.clone());
        let known_tip = known.map(|k| k.tip.as_str()).or(before);
        let commits = match known_tip {
            Some(prev)
                if !truncated
                    && before.is_some_and(|b| b.eq_ignore_ascii_case(prev))
                    && !payload_commits.is_empty() =>
            {
                payload_commits
            }
            Some(prev) => self
                .api
                .commits_between(canonical, prev, after)
                .await
                .map_err(|e| e.to_string())?,
            None => payload_commits,
        };
        self.settle_default_commits(project, canonical, after, known_work, commits)
            .await
    }

    async fn settle_default_commits(
        &self,
        project: &Watched,
        canonical: &CanonicalRemote,
        after: &str,
        known_work: Vec<GitWork>,
        commits: Vec<ForgeCommit>,
    ) -> Result<usize, String> {
        let place = Place {
            name: project.default_branch.clone(),
            tip: after.to_owned(),
        };
        let mut trailers = Vec::new();
        let count = commits.len();
        for commit in &commits {
            let refs = ids::refs_values(&commit.message);
            if !refs.is_empty() {
                trailers.push(crate::git::watch::Commit {
                    hash: commit.sha.clone(),
                    refs,
                });
            }
        }
        let mut branches = Vec::new();
        let mut remaining_work = Vec::new();
        for work in known_work {
            let in_commits = commits
                .iter()
                .any(|c| c.sha.eq_ignore_ascii_case(&work.tip));
            let relevant = project.claims.iter().any(|c| c.branch == work.branch)
                || !ids::in_branch_keys(&work.branch, &project.key, &project.old_keys).is_empty();
            let (landed_in_push, dropped) = if in_commits {
                (true, false)
            } else if relevant {
                match self.api.is_ancestor(canonical, &work.tip, after).await {
                    Ok(check) if !check.found => (false, true),
                    Ok(check) => (check.is_ancestor, false),
                    Err(_) => (false, false),
                }
            } else {
                (false, false)
            };
            if landed_in_push {
                self.remove_base_tip(&project.key, &work.branch);
                branches.push(Candidate {
                    branch: work.branch,
                    tip: work.tip.clone(),
                    work: work.tip,
                });
            } else if dropped {
                self.remove_base_tip(&project.key, &work.branch);
            } else {
                remaining_work.push(work);
            }
        }
        cap_work(&mut remaining_work);
        let mut landed = Vec::new();
        for candidate in branches {
            let since_claim = self
                .matching_claims_reached(
                    canonical,
                    &project.claims,
                    &candidate.branch,
                    &candidate.work,
                )
                .await?;
            landed.push(Landed::Branch {
                branch: candidate.branch,
                tip: candidate.tip,
                claims: since_claim,
                place: place.clone(),
            });
        }
        for commit in trailers {
            landed.push(Landed::Trailer {
                commit: commit.hash,
                refs: commit.refs,
                place: place.clone(),
            });
        }
        if !landed.is_empty() {
            landings::settle(&self.store, project, landed)
                .await
                .map_err(|e| format!("{e:?}"))?;
        }
        let next_watch = fresh_watch(project, after.to_owned(), remaining_work);
        landings::save(&self.store, project, next_watch)
            .await
            .map_err(|e| format!("{e:?}"))?;
        Ok(count)
    }

    async fn handle_pr_merged(
        &self,
        project: &Watched,
        canonical: &CanonicalRemote,
        pr: &MergedPullRequest,
    ) -> Result<usize, String> {
        let place = Place {
            name: project.default_branch.clone(),
            tip: pr.merge_commit_sha.clone(),
        };
        let reach_target = pr.head_sha.as_deref().unwrap_or(&pr.merge_commit_sha);
        let since_claim = self
            .matching_claims_reached(canonical, &project.claims, &pr.head_branch, reach_target)
            .await?;
        let mut landed = vec![Landed::Branch {
            branch: pr.head_branch.clone(),
            tip: pr.merge_commit_sha.clone(),
            claims: since_claim,
            place: place.clone(),
        }];

        let mut refs = ids::refs_values(&pr.body);
        refs.extend(ids::refs_values(&pr.title));
        if !refs.is_empty() {
            landed.push(Landed::Trailer {
                commit: pr.merge_commit_sha.clone(),
                refs,
                place,
            });
        }

        landings::settle(&self.store, project, landed)
            .await
            .map_err(|e| format!("{e:?}"))?;

        if let Some(mut watch) = known_watch(project).cloned()
            && watch.work.iter().any(|w| w.branch == pr.head_branch)
        {
            watch.work.retain(|w| w.branch != pr.head_branch);
            landings::save(&self.store, project, watch)
                .await
                .map_err(|e| format!("{e:?}"))?;
        }
        self.remove_base_tip(&project.key, &pr.head_branch);
        Ok(1)
    }

    async fn matching_claims_reached(
        &self,
        canonical: &CanonicalRemote,
        claims: &[ClaimedWork],
        branch: &str,
        head_sha: &str,
    ) -> Result<Vec<ClaimedWork>, String> {
        let mut matched = Vec::new();
        for claim in claims.iter().filter(|c| c.branch == branch) {
            if claim.tip_at_start.eq_ignore_ascii_case(head_sha) {
                matched.push(claim.clone());
            } else {
                let check = self
                    .api
                    .is_ancestor(canonical, &claim.tip_at_start, head_sha)
                    .await
                    .map_err(|e| e.to_string())?;
                if check.found && check.is_ancestor {
                    matched.push(claim.clone());
                }
            }
        }
        Ok(matched)
    }

    async fn ensure_watch(
        &self,
        project: &Watched,
        canonical: &CanonicalRemote,
    ) -> Result<Option<GitWatch>, String> {
        if let Some(watch) = known_watch(project) {
            return Ok(Some(watch.clone()));
        }
        let Some(head_sha) = self
            .api
            .default_branch_head(canonical, &project.default_branch)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        Ok(Some(fresh_watch(project, head_sha, Vec::new())))
    }

    async fn update_branch_work(
        &self,
        project: &Watched,
        canonical: &CanonicalRemote,
        branch: &str,
        after: &str,
        deleted: bool,
    ) -> Result<(), String> {
        let Some(mut watch) = self.ensure_watch(project, canonical).await? else {
            return Ok(());
        };
        let tip = (!deleted && !is_zero_sha(after)).then_some(after);
        watch.work.retain(|w| w.branch != branch);
        if let Some(tip) = tip {
            self.cache_base_tip(&project.key, branch, tip);
            watch.work.push(GitWork {
                branch: branch.to_owned(),
                tip: tip.to_owned(),
            });
            cap_work(&mut watch.work);
        } else {
            self.remove_base_tip(&project.key, branch);
        }
        landings::save(&self.store, project, watch)
            .await
            .map_err(|e| format!("{e:?}"))
    }

    pub async fn evaluate_checks_for_project(
        &self,
        project: &Watched,
        canonical: &CanonicalRemote,
    ) -> Result<bool, String> {
        let waiting = checks::waiting(&self.store, &project.key)
            .await
            .map_err(|e| format!("{e:?}"))?;
        if waiting.is_empty() {
            return Ok(false);
        }
        let mut verdicts: BTreeMap<String, Verdict> = BTreeMap::new();
        for issue in &waiting {
            for commit in &issue.landed {
                if verdicts.contains_key(commit) {
                    continue;
                }
                let Some(expects) = Self::optional_unconfigured(self.api.expects_actions(
                    canonical,
                    commit,
                    &self.tree_cache,
                ))
                .await?
                else {
                    return Ok(false);
                };
                let Some(found) = Self::optional_unconfigured(self.api.commit_checks(
                    canonical,
                    commit,
                    &project.default_branch,
                ))
                .await?
                else {
                    return Ok(false);
                };
                verdicts.insert(commit.clone(), Verdict::of(commit.clone(), found, expects));
            }
        }
        for issue in waiting {
            checks::settle_issue(
                &self.store,
                project,
                &issue.issue,
                &issue.landed,
                &verdicts,
                true,
            )
            .await
            .map_err(|e| format!("{e:?}"))?;
        }
        Ok(true)
    }

    async fn optional_unconfigured<T>(
        fut: impl std::future::Future<Output = Result<T, ForgeError>>,
    ) -> Result<Option<T>, String> {
        match fut.await {
            Ok(value) => Ok(Some(value)),
            Err(ForgeError::Unconfigured { .. }) => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    async fn project_git_info(
        &self,
        project_key: &str,
        branches: &[String],
    ) -> Result<(String, String, BTreeMap<String, String>), String> {
        let key = project_key.to_owned();
        let wanted: BTreeSet<String> = branches.iter().cloned().collect();
        self.store
            .read::<_, StoreError, _>(AsOf::Now, move |view| {
                let project = view.project(&key)?.ok_or_else(|| StoreError::NotFound {
                    kind: Kind::Project,
                    id: key.clone(),
                })?;
                let remote = project.remote.ok_or_else(|| StoreError::NotFound {
                    kind: Kind::Project,
                    id: key.clone(),
                })?;
                let mut tips = BTreeMap::new();
                if !wanted.is_empty()
                    && let Some(watch) = view.git_watch(&key)?
                {
                    for work in watch.work {
                        if wanted.contains(&work.branch) {
                            tips.insert(work.branch, work.tip);
                        }
                    }
                }
                Ok((remote, project.default_branch, tips))
            })
            .await
            .map_err(|e| e.to_string())
    }

    fn cached_base_tip(&self, project_key: &str, branch: &str) -> Option<String> {
        super::cache_get(
            &self.base_tips,
            &(project_key.to_owned(), branch.to_owned()),
        )
    }

    fn cache_base_tip(&self, project_key: &str, branch: &str, tip: &str) {
        super::cache_insert(
            &self.base_tips,
            MAX_ANCESTRY_CACHE,
            (project_key.to_owned(), branch.to_owned()),
            tip.to_owned(),
        );
    }

    fn remove_base_tip(&self, project_key: &str, branch: &str) {
        self.base_tips
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(project_key.to_owned(), branch.to_owned()));
    }

    fn cached_ancestry(&self, project_key: &str, base_tip: &str, head_sha: &str) -> Option<bool> {
        super::cache_get(
            &self.ancestry_cache,
            &(
                project_key.to_owned(),
                base_tip.to_owned(),
                head_sha.to_owned(),
            ),
        )
    }

    fn cache_ancestry(&self, project_key: &str, base_tip: &str, head_sha: &str, value: bool) {
        super::cache_insert(
            &self.ancestry_cache,
            MAX_ANCESTRY_CACHE,
            (
                project_key.to_owned(),
                base_tip.to_owned(),
                head_sha.to_owned(),
            ),
            value,
        );
    }
}

fn fresh_watch(project: &Watched, tip: String, work: Vec<GitWork>) -> GitWatch {
    GitWatch {
        repository: project.repository.clone(),
        default_branch: project.default_branch.clone(),
        tip,
        upstream: None,
        work,
    }
}

fn known_watch(project: &Watched) -> Option<&GitWatch> {
    project
        .known
        .as_ref()
        .filter(|k| watch::continues(k, &project.repository, &project.default_branch))
}

fn event_remote(event: &ForgeEvent) -> Option<&str> {
    match event {
        ForgeEvent::Push { remote, .. } => Some(remote.as_str()),
        ForgeEvent::PullRequestMerged(pr) => Some(pr.remote.as_str()),
        ForgeEvent::CheckUpdated { remote } => Some(remote.as_str()),
        ForgeEvent::Ignored => None,
    }
}

fn cap_work(work: &mut Vec<GitWork>) {
    if work.len() > MAX_TRACKED_BRANCHES {
        let excess = work.len() - MAX_TRACKED_BRANCHES;
        work.drain(..excess);
    }
}

pub struct ForgeGitRuntime {
    service: Arc<ForgeService>,
}

impl GitRuntime for ForgeGitRuntime {
    fn default_branch(&self, _repository: &str) -> Option<String> {
        None
    }

    fn branch_tip<'a>(
        &'a self,
        _repository: &'a str,
        _branch: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, String>> {
        Box::pin(std::future::ready(Ok(None)))
    }

    fn contained_branches<'a>(
        &'a self,
        _repository: &'a str,
        _branch: &'a str,
        _bases: &'a [String],
    ) -> BoxFuture<'a, Result<BTreeSet<String>, String>> {
        Box::pin(std::future::ready(Ok(BTreeSet::new())))
    }

    fn contained_remote_branches<'a>(
        &'a self,
        project_key: &'a str,
        remote: &'a str,
        head_sha: &'a str,
        bases: &'a [String],
    ) -> BoxFuture<'a, Result<BTreeSet<String>, String>> {
        Box::pin(async move {
            let Some(canonical) = parse_remote(remote) else {
                return Ok(BTreeSet::new());
            };
            let (bound_remote, _, tips) = self
                .service
                .project_git_info(project_key, bases)
                .await
                .unwrap_or_default();
            if bound_remote != canonical.url {
                return Ok(BTreeSet::new());
            }
            let mut contained = BTreeSet::new();
            for base_branch in bases {
                let persisted_tip = tips.get(base_branch).map(String::as_str);
                let mem_tip = self.service.cached_base_tip(project_key, base_branch);
                if let Some(base_tip) = persisted_tip.or(mem_tip.as_deref())
                    && let Some(hit) = self
                        .service
                        .cached_ancestry(project_key, base_tip, head_sha)
                {
                    if hit {
                        contained.insert(base_branch.clone());
                    }
                    continue;
                }
                let Ok(check) = self
                    .service
                    .api
                    .is_ancestor(&canonical, base_branch, head_sha)
                    .await
                else {
                    continue;
                };
                if !check.found {
                    continue;
                }
                let cache_tip = if let Some(tip) = persisted_tip {
                    tip.to_owned()
                } else {
                    let chosen = check
                        .ancestor_sha
                        .clone()
                        .unwrap_or_else(|| format!("branch:{base_branch}"));
                    self.service
                        .cache_base_tip(project_key, base_branch, &chosen);
                    chosen
                };
                self.service
                    .cache_ancestry(project_key, &cache_tip, head_sha, check.is_ancestor);
                if check.is_ancestor {
                    contained.insert(base_branch.clone());
                }
            }
            Ok(contained)
        })
    }

    fn confirm_deployed<'a>(
        &'a self,
        project_key: &'a str,
        commit: &'a str,
        candidates: &'a BTreeSet<String>,
    ) -> BoxFuture<'a, Result<DeployedCommitHistory, AdvanceGitError>> {
        Box::pin(async move {
            let (remote, default_branch, _) = self
                .service
                .project_git_info(project_key, &[])
                .await
                .map_err(AdvanceGitError::ScanFailed)?;
            let canonical = parse_remote(&remote)
                .ok_or_else(|| AdvanceGitError::ScanFailed(format!("invalid remote {remote}")))?;
            let on_default = self
                .service
                .api
                .is_ancestor(&canonical, commit, &default_branch)
                .await
                .map_err(|e| AdvanceGitError::ScanFailed(e.to_string()))?;
            if !on_default.found {
                return Err(AdvanceGitError::NotInRepository {
                    commit: commit.to_owned(),
                });
            }
            if !on_default.is_ancestor {
                return Err(AdvanceGitError::NotOnDefaultBranch {
                    commit: commit.to_owned(),
                });
            }
            let mut reachable = BTreeSet::new();
            for candidate in candidates {
                if candidate.eq_ignore_ascii_case(commit) {
                    reachable.insert(candidate.clone());
                    continue;
                }
                let check = self
                    .service
                    .api
                    .is_ancestor(&canonical, candidate, commit)
                    .await
                    .map_err(|e| AdvanceGitError::ScanFailed(e.to_string()))?;
                if check.found && check.is_ancestor {
                    reachable.insert(candidate.clone());
                }
            }
            Ok(DeployedCommitHistory {
                binding: remote,
                default_branch,
                reachable,
            })
        })
    }

    fn is_remote(&self) -> bool {
        true
    }

    fn has_watcher(&self) -> bool {
        true
    }
}
