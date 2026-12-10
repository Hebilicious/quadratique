use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::actor::{Actor, ActorKind, Principal};
use super::stack::Base;
use super::workflow::{Category, Status, Workflow};

pub type IssueId = String;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Assignee {
    Human {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user: Option<String>,
    },
    Agent {
        role: String,
    },
}

impl Assignee {
    pub fn human() -> Assignee {
        Assignee::Human { user: None }
    }

    pub fn human_user(user: impl Into<String>) -> Assignee {
        Assignee::Human {
            user: Some(user.into()),
        }
    }

    pub fn is(&self, actor: &Actor) -> bool {
        match self {
            Assignee::Human { user: None } => actor.kind == ActorKind::Human,
            Assignee::Human {
                user: Some(user_id),
            } => actor.kind == ActorKind::Human && actor.user_id() == Some(user_id.as_str()),
            Assignee::Agent { role } => {
                actor.kind == ActorKind::Agent && actor.role.as_ref() == Some(role)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claim {
    pub holder: Actor,
    pub branch: String,
    pub worktree: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    pub since: String,
}

impl Claim {
    pub fn holder_key(&self) -> HolderKey {
        HolderKey::of(&self.holder, self.machine.as_deref(), &self.worktree)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HolderKey(String);

impl HolderKey {
    fn of(actor: &Actor, machine: Option<&str>, worktree: &str) -> HolderKey {
        let principal = actor.principal.as_ref().map(|p| (p.kind(), p.id()));
        let kind = match actor.kind {
            ActorKind::Human => "human",
            ActorKind::Agent => "agent",
        };
        HolderKey(serde_json::json!([principal, kind, actor.name, machine, worktree]).to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WorkingCopy {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The base branches that git verified `branch` contains, in `repository`; `None` when no
    /// decision asked git.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contains: Option<BTreeSet<String>>,
}

impl WorkingCopy {
    pub fn matches_binding(&self, repository: Option<&str>, remote: Option<&str>) -> bool {
        (remote.is_some() && remote == self.remote.as_deref())
            || (repository.is_some() && repository == self.repository.as_deref())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Caller {
    pub actor: Actor,
    #[serde(default)]
    pub working_copy: WorkingCopy,
}

impl Caller {
    pub fn with_principal(mut self, principal: Principal) -> Self {
        self.actor.principal = Some(principal);
        self
    }

    pub fn holder_key(&self) -> HolderKey {
        HolderKey::of(
            &self.actor,
            self.working_copy.machine.as_deref(),
            self.working_copy.worktree.as_deref().unwrap_or_default(),
        )
    }

    pub fn holds(&self, claim: &Claim) -> bool {
        self.holder_key() == claim.holder_key() || self.in_session_of(&claim.holder)
    }

    fn in_session_of(&self, holder: &Actor) -> bool {
        self.actor.principal == holder.principal
            && self
                .actor
                .agent_session()
                .is_some_and(|session| holder.agent_session() == Some(session))
    }

    pub fn is_human(&self) -> bool {
        self.actor.kind == ActorKind::Human
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub id: IssueId,
    pub status: Status,
    pub category: Category,
    pub revision: u64,
    pub claim: Option<Claim>,
    pub assignee: Option<Assignee>,
    /// The issues this one is stacked on.
    pub bases: Vec<Base>,
}

impl Issue {
    pub fn assigned_to_human(&self) -> bool {
        matches!(self.assignee, Some(Assignee::Human { .. }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub workflow: Workflow,
    pub default_branch: String,
    pub repository: Option<String>,
    pub remote: Option<String>,
}

impl Project {
    pub fn matches_working_copy(&self, working_copy: &WorkingCopy) -> bool {
        working_copy.matches_binding(self.repository.as_deref(), self.remote.as_deref())
    }
}
