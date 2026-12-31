use serde::Deserialize;

use super::failure::Failure;
use super::issue::{Caller, Claim, Issue, Project};
use super::readiness::{Readiness, Wait, readiness};
use super::stack::{Stage, may_reach};
use super::workflow::{Category, Status, Workflow};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Claim {
        waits: Vec<Wait>,
        at: String,
        worktree: Option<String>,
    },
    Release,
    Finish,
    Update {
        revision: u64,
        status: Option<Status>,
        changes_assignee: bool,
    },
    Merge {
        landing: Landing,
    },
    Advance {
        status: Status,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Landing {
    Branch {
        branch: String,
        since_claim: bool,
    },
    Trailer,
    /// A landing that an earlier `Merge` confirmed and its bases held back.
    Held,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Unchanged,
    Changed(Change),
    /// An agent gave the human's words with less than high confidence: nothing moves, and the
    /// issue waits for the human.
    LeftForHuman,
}

/// How sure an agent is that the human's words it gives decide the issue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    High,
    Medium,
    Low,
}

impl Confidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Confidence::High => "high",
            Confidence::Medium => "medium",
            Confidence::Low => "low",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub status: Status,
    pub claim: ClaimAfter,
    pub takes_evidence: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClaimAfter {
    Kept,
    Started(Box<Claim>),
    Ended,
    /// The claim ends at the call of an agent that did not hold it: the issue records a note
    /// that names that agent and the former holder. `keeps_status` is true for an in-review
    /// release (which keeps the status and any held landing) and false when the release moves
    /// the issue back to the workflow's `release` status.
    Freed {
        former: Box<Claim>,
        keeps_status: bool,
    },
}

pub fn decide(
    event: &Event,
    issue: &Issue,
    caller: &Caller,
    project: &Project,
) -> Result<Outcome, Failure> {
    decide_with(event, issue, caller, project, false)
}

/// `decide` for a call that may carry the human's words, with the caller's confidence that
/// they decide the issue: decision record 0002, rule 4.
pub fn decide_on_word(
    event: &Event,
    issue: &Issue,
    caller: &Caller,
    project: &Project,
    word: Option<Confidence>,
) -> Result<Outcome, Failure> {
    let word = word.filter(|_| uses_human_word(event, issue, caller, project));
    let outcome = decide_with(event, issue, caller, project, word.is_some())?;
    let changes = match (&outcome, event) {
        (Outcome::Changed(_), _) => true,
        (
            Outcome::Unchanged,
            Event::Update {
                status: None,
                changes_assignee,
                ..
            },
        ) => *changes_assignee,
        _ => false,
    };
    match word {
        Some(Confidence::Medium | Confidence::Low) if changes => Ok(Outcome::LeftForHuman),
        _ => Ok(outcome),
    }
}

fn is_human_only(issue: &Issue, caller: &Caller) -> bool {
    !caller.is_human() && issue.assigned_to_human()
}

fn in_review_stage(issue: &Issue, project: &Project) -> bool {
    Stage::of(&project.workflow, &issue.status, Some(issue.category)) == Stage::InReview
}

fn release_needs_human_word(issue: &Issue, caller: &Caller, project: &Project) -> bool {
    !caller.is_human()
        && issue
            .claim
            .as_ref()
            .is_some_and(|claim| !caller.holds(claim))
        && !in_review_stage(issue, project)
}

pub fn uses_human_word(event: &Event, issue: &Issue, caller: &Caller, project: &Project) -> bool {
    is_human_only(issue, caller)
        || (matches!(event, Event::Release) && release_needs_human_word(issue, caller, project))
}

fn decide_with(
    event: &Event,
    issue: &Issue,
    caller: &Caller,
    project: &Project,
    on_human_word: bool,
) -> Result<Outcome, Failure> {
    let rules = Rules {
        issue,
        caller,
        project,
        on_human_word,
    };
    let outcome = match event {
        Event::Claim {
            waits,
            at,
            worktree,
        } => rules.claim(waits, at, worktree.as_deref()),
        Event::Release => rules.release(),
        Event::Finish => rules.finish(),
        Event::Update {
            revision,
            status,
            changes_assignee,
        } => rules.update(*revision, status.as_deref(), *changes_assignee),
        Event::Merge { landing } => rules.merge(landing),
        Event::Advance { status } => rules.advance(status),
    }?;
    if let Outcome::Changed(change) = &outcome {
        may_reach(issue, &project.workflow, &change.status)?;
    }
    Ok(outcome)
}

pub fn create_status(workflow: &Workflow, requested: Option<&str>) -> Result<Status, Failure> {
    match requested {
        Some(status) if workflow.category_of(status).is_some() => Ok(status.to_string()),
        Some(status) => Err(unknown_status(workflow, status)),
        None => Ok(workflow
            .first_of(Category::Unstarted)
            .unwrap_or(&workflow.moves.release)
            .clone()),
    }
}

fn unknown_status(workflow: &Workflow, status: &str) -> Failure {
    Failure::UnknownStatus {
        status: status.to_string(),
        statuses: workflow.keys(),
    }
}

struct Rules<'a> {
    issue: &'a Issue,
    caller: &'a Caller,
    project: &'a Project,
    /// The call gives the human's words, so `HumanOnly` (and `Held` on `Event::Release` before
    /// review) does not stop it: `decide_on_word` decides what a confidence below high leaves.
    on_human_word: bool,
}

impl Rules<'_> {
    fn moves_to(&self, status: &Status, claim: ClaimAfter, takes_evidence: bool) -> Outcome {
        Outcome::Changed(Change {
            status: status.clone(),
            claim,
            takes_evidence,
        })
    }

    fn in_merge_status(&self) -> bool {
        self.project.workflow.is_merge(&self.issue.status)
    }

    fn in_review_stage(&self) -> bool {
        in_review_stage(self.issue, self.project)
    }

    /// The place of `HumanOnly` in the order of refusals.
    fn human_only(&self) -> Result<(), Failure> {
        if !self.on_human_word && is_human_only(self.issue, self.caller) {
            return Err(Failure::HumanOnly);
        }
        Ok(())
    }

    fn caller_holds(&self) -> bool {
        self.issue
            .claim
            .as_ref()
            .is_some_and(|claim| self.caller.holds(claim))
    }

    fn held(&self, claim: &Claim) -> Failure {
        Failure::Held {
            issue: self.issue.id.clone(),
            claim: Box::new(claim.clone()),
        }
    }

    fn claim(&self, waits: &[Wait], at: &str, named: Option<&str>) -> Result<Outcome, Failure> {
        let working_copy = &self.caller.working_copy;
        let (Some(worktree), Some(branch)) = (&working_copy.worktree, &working_copy.branch) else {
            return Err(Failure::NoWorkingCopy);
        };
        let in_project = self.project.matches_working_copy(working_copy);
        let in_named_worktree = named.is_none_or(|named| named == worktree && in_project);
        if !in_named_worktree {
            return Err(Failure::NoWorkingCopy);
        }
        if let Some(claim) = &self.issue.claim {
            return if self.caller.holds(claim) {
                Ok(Outcome::Unchanged)
            } else {
                Err(self.held(claim))
            };
        }
        match readiness(self.issue, waits, self.caller) {
            Readiness::Ready => {
                let claim = Claim {
                    holder: self.caller.actor.clone(),
                    branch: branch.clone(),
                    worktree: worktree.clone(),
                    machine: working_copy.machine.clone(),
                    since: at.to_string(),
                };
                Ok(self.moves_to(
                    &self.project.workflow.moves.claim,
                    ClaimAfter::Started(Box::new(claim)),
                    false,
                ))
            }
            Readiness::NotReady { reasons, blockers } => Err(Failure::NotReady {
                issue: self.issue.id.clone(),
                status: self.issue.status.clone(),
                category: self.issue.category,
                reasons,
                blockers,
            }),
        }
    }

    fn update(
        &self,
        revision: u64,
        status: Option<&str>,
        changes_assignee: bool,
    ) -> Result<Outcome, Failure> {
        if revision != self.issue.revision {
            return Err(Failure::Stale {
                revision: self.issue.revision,
            });
        }
        let Some(status) = status else {
            if changes_assignee {
                self.human_only()?;
            }
            return Ok(Outcome::Unchanged);
        };
        let workflow = &self.project.workflow;
        let Some(category) = workflow.category_of(status) else {
            return Err(unknown_status(workflow, status));
        };
        self.human_only()?;
        if let Some(claim) = &self.issue.claim
            && !self.caller.holds(claim)
            && !self.caller.is_human()
        {
            return Err(self.held(claim));
        }
        let status = status.to_string();
        let claim = if workflow.is_merge(&status) || category != Category::Started {
            ClaimAfter::Ended
        } else {
            ClaimAfter::Kept
        };
        Ok(self.moves_to(&status, claim, false))
    }

    fn advance(&self, status: &str) -> Result<Outcome, Failure> {
        let workflow = &self.project.workflow;
        let waits_before_status = match (
            workflow
                .moves
                .merge
                .as_deref()
                .and_then(|merge| workflow.position(merge)),
            workflow.position(&self.issue.status),
            workflow.position(status),
        ) {
            (Some(merge), Some(current), Some(target)) => merge <= current && current < target,
            _ => false,
        };
        let resolved_before_merge = self.issue.category.is_resolved() && !self.in_merge_status();
        if resolved_before_merge || !waits_before_status {
            return Ok(Outcome::Unchanged);
        }
        self.update(self.issue.revision, Some(status), false)
    }

    fn release(&self) -> Result<Outcome, Failure> {
        let Some(claim) = &self.issue.claim else {
            return Ok(Outcome::Unchanged);
        };
        self.human_only()?;
        if self.caller.holds(claim) || self.caller.is_human() {
            return Ok(self.moves_to(
                &self.project.workflow.moves.release,
                ClaimAfter::Ended,
                false,
            ));
        }
        if self.in_review_stage() {
            return Ok(self.moves_to(
                &self.issue.status,
                ClaimAfter::Freed {
                    former: Box::new(claim.clone()),
                    keeps_status: true,
                },
                false,
            ));
        }
        if self.on_human_word {
            return Ok(self.moves_to(
                &self.project.workflow.moves.release,
                ClaimAfter::Freed {
                    former: Box::new(claim.clone()),
                    keeps_status: false,
                },
                false,
            ));
        }
        Err(self.held(claim))
    }

    fn finish(&self) -> Result<Outcome, Failure> {
        let workflow = &self.project.workflow;
        let review = || self.moves_to(&workflow.moves.review, ClaimAfter::Kept, true);
        if self.issue.category == Category::Canceled {
            return Err(Failure::Resolved {
                issue: self.issue.id.clone(),
                status: self.issue.status.clone(),
            });
        }
        if self.issue.category == Category::Completed || self.in_merge_status() {
            return Ok(Outcome::Unchanged);
        }
        self.human_only()?;
        if !self.caller.is_human() && !self.caller_holds() {
            return Err(match &self.issue.claim {
                Some(claim) => self.held(claim),
                None => Failure::NotClaimed {
                    issue: self.issue.id.clone(),
                },
            });
        }
        match &self.issue.claim {
            Some(claim)
                if self.caller.holds(claim) && claim.branch != self.project.default_branch =>
            {
                Ok(review())
            }
            _ => Ok(match workflow.merged_from() {
                Some(status) => self.moves_to(status, ClaimAfter::Ended, true),
                None => review(),
            }),
        }
    }

    fn merge(&self, landing: &Landing) -> Result<Outcome, Failure> {
        let Some(merge) = &self.project.workflow.moves.merge else {
            return Ok(Outcome::Unchanged);
        };
        if self.issue.category.is_resolved() || self.in_merge_status() {
            return Ok(Outcome::Unchanged);
        }
        let lands = match (&self.issue.claim, landing) {
            (None, _) | (_, Landing::Held) => true,
            (
                Some(claim),
                Landing::Branch {
                    branch,
                    since_claim,
                },
            ) => *since_claim && claim.branch == *branch,
            (Some(_), Landing::Trailer) => true,
        };
        if !lands {
            return Ok(Outcome::Unchanged);
        }
        Ok(self.moves_to(merge, ClaimAfter::Ended, false))
    }
}
