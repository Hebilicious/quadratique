use serde::{Deserialize, Serialize};

use super::issue::Assignee;
use super::workflow::Category;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportedIssue {
    pub key: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<Assignee>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<Link>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations: Option<Vec<ImportedRelation>>,
}

/// `issue <kind> key`: a relation from an imported issue to another issue of the same source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportedRelation {
    pub kind: String,
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub kind: String,
    pub id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Create,
    Update,
    Reopen,
    Finish,
    Leave,
}

pub fn step(issue: Option<Category>, reported: bool, complete: bool) -> Step {
    match (issue, reported) {
        (None, true) => Step::Create,
        (None, false) => Step::Leave,
        (Some(Category::Canceled), _) => Step::Leave,
        (Some(Category::Completed), true) => Step::Reopen,
        (Some(Category::Completed), false) => Step::Leave,
        (Some(_), true) => Step::Update,
        (Some(_), false) if complete => Step::Finish,
        (Some(_), false) => Step::Leave,
    }
}

/// The most relations one import may add: each new `blocks` is checked against every wait of the board.
pub const MAX_RELATIONS_ADDED_IN_ONE_IMPORT: usize = 1_000;
