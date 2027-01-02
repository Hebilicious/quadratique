use serde::{Deserialize, Serialize};

use super::failure::{Failure, MoveProblem};

pub type Status = String;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Backlog,
    Unstarted,
    Started,
    Completed,
    Canceled,
}

impl Category {
    pub fn is_resolved(self) -> bool {
        matches!(self, Category::Completed | Category::Canceled)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Move {
    Claim,
    Review,
    Merge,
    Release,
    Checks,
}

impl Move {
    fn allows(self, category: Category) -> bool {
        match self {
            Move::Claim | Move::Review => category == Category::Started,
            Move::Merge => matches!(category, Category::Started | Category::Completed),
            Move::Release => category == Category::Unstarted,
            Move::Checks => category != Category::Canceled,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowStatus {
    pub key: Status,
    pub name: String,
    pub category: Category,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moves {
    pub claim: Status,
    pub review: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<Status>,
    pub release: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<Status>,
}

impl Moves {
    fn each(&self) -> Vec<(Move, &Status)> {
        let mut each = vec![(Move::Claim, &self.claim), (Move::Review, &self.review)];
        each.extend(self.merge.iter().map(|status| (Move::Merge, status)));
        each.push((Move::Release, &self.release));
        each.extend(self.checks.iter().map(|status| (Move::Checks, status)));
        each
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workflow {
    pub statuses: Vec<WorkflowStatus>,
    pub moves: Moves,
}

impl Workflow {
    pub fn category_of(&self, status: &str) -> Option<Category> {
        self.statuses
            .iter()
            .find(|candidate| candidate.key == status)
            .map(|found| found.category)
    }

    pub(super) fn keys(&self) -> Vec<Status> {
        self.statuses
            .iter()
            .map(|status| status.key.clone())
            .collect()
    }

    pub fn position(&self, status: &str) -> Option<usize> {
        self.statuses
            .iter()
            .position(|candidate| candidate.key == status)
    }

    pub fn is_before(&self, status: &str, target: &str) -> bool {
        matches!(
            (self.position(status), self.position(target)),
            (Some(status), Some(target)) if status < target
        )
    }

    pub fn is_merge(&self, status: &str) -> bool {
        self.moves.merge.as_deref() == Some(status)
    }

    pub(super) fn merged_from(&self) -> Option<&Status> {
        self.moves
            .merge
            .as_ref()
            .or_else(|| self.first_of(Category::Completed))
    }

    pub fn after_merge(&self, status: &str) -> Result<(), Failure> {
        if self.category_of(status).is_none() {
            return Err(Failure::UnknownStatus {
                status: status.to_string(),
                statuses: self.keys(),
            });
        }
        let after: Vec<Status> = self
            .statuses
            .iter()
            .skip_while(|candidate| !self.is_merge(&candidate.key))
            .skip(1)
            .filter(|candidate| candidate.category != Category::Canceled)
            .map(|candidate| candidate.key.clone())
            .collect();
        if after.iter().any(|candidate| candidate == status) {
            Ok(())
        } else {
            Err(Failure::NotAfterMerge {
                status: status.to_string(),
                statuses: after,
            })
        }
    }

    pub fn first_of(&self, category: Category) -> Option<&Status> {
        self.statuses
            .iter()
            .find(|status| status.category == category)
            .map(|status| &status.key)
    }

    pub fn validate(&self) -> Result<(), Failure> {
        for (index, status) in self.statuses.iter().enumerate() {
            if self.statuses[..index]
                .iter()
                .any(|earlier| earlier.key == status.key)
            {
                return Err(Failure::DuplicateStatus {
                    status: status.key.clone(),
                });
            }
        }
        for (r#move, status) in self.moves.each() {
            let problem = match self.category_of(status) {
                None => Some(MoveProblem::Missing),
                Some(category) if !r#move.allows(category) => Some(MoveProblem::Category),
                Some(_)
                    if matches!(r#move, Move::Claim | Move::Review) && self.is_merge(status) =>
                {
                    Some(MoveProblem::Merge)
                }
                Some(_)
                    if r#move == Move::Checks
                        && !self
                            .moves
                            .merge
                            .as_deref()
                            .is_some_and(|merge| self.is_before(merge, status)) =>
                {
                    Some(MoveProblem::Order)
                }
                Some(_) => None,
            };
            if let Some(problem) = problem {
                return Err(Failure::InvalidMove {
                    r#move,
                    status: status.clone(),
                    problem,
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::actor::Actor;
    use super::super::issue::{Caller, Issue, Project, WorkingCopy};
    use super::super::lifecycle::{Change, ClaimAfter, Event, Landing, Outcome, decide};
    use super::super::stack::Stage;
    use super::*;

    fn without_merge() -> Workflow {
        serde_json::from_value(json!({
            "statuses": [
                { "key": "todo", "name": "Todo", "category": "unstarted" },
                { "key": "doing", "name": "Doing", "category": "started" },
                { "key": "review", "name": "Review", "category": "started" },
                { "key": "done", "name": "Done", "category": "completed" },
                { "key": "archived", "name": "Archived", "category": "completed" },
            ],
            "moves": { "claim": "doing", "review": "review", "release": "todo" },
        }))
        .expect("a workflow with no merge move")
    }

    fn decided(event: &Event, workflow: &Workflow) -> Outcome {
        let issue = Issue {
            id: "BIZ-1".into(),
            status: "doing".into(),
            category: Category::Started,
            revision: 1,
            claim: None,
            assignee: None,
            bases: Vec::new(),
        };
        let human = Caller {
            actor: Actor::human(Some("sam")),
            working_copy: WorkingCopy::default(),
        };
        let project = Project {
            workflow: workflow.clone(),
            default_branch: "main".into(),
            repository: None,
            remote: None,
        };
        decide(event, &issue, &human, &project).expect("no refusal")
    }

    #[test]
    fn a_workflow_with_no_merge_move_is_valid_and_keeps_the_move_out_of_its_json() {
        let workflow = without_merge();
        assert_eq!(workflow.validate(), Ok(()));
        assert_eq!(
            serde_json::to_value(&workflow.moves).unwrap(),
            json!({ "claim": "doing", "review": "review", "release": "todo" })
        );
    }

    #[test]
    fn a_checks_move_needs_a_merge_move() {
        let mut workflow = without_merge();
        workflow.moves.checks = Some("done".into());
        assert_eq!(
            workflow.validate(),
            Err(Failure::InvalidMove {
                r#move: Move::Checks,
                status: "done".into(),
                problem: MoveProblem::Order,
            })
        );
    }

    #[test]
    fn no_status_is_after_the_merge_and_no_landing_or_advance_moves_an_issue_without_a_merge_move()
    {
        let workflow = without_merge();
        assert_eq!(
            workflow.after_merge("done"),
            Err(Failure::NotAfterMerge {
                status: "done".into(),
                statuses: Vec::new(),
            })
        );
        for event in [
            Event::Merge {
                landing: Landing::Trailer,
            },
            Event::Advance {
                status: "done".into(),
            },
        ] {
            assert_eq!(decided(&event, &workflow), Outcome::Unchanged, "{event:?}");
        }
    }

    #[test]
    fn without_a_merge_move_a_finish_completes_the_issue_and_completed_work_counts_as_merged() {
        let mut workflow = without_merge();
        let moved = |status: &str, claim| {
            Outcome::Changed(Change {
                status: status.into(),
                claim,
                takes_evidence: true,
            })
        };
        assert_eq!(
            decided(&Event::Finish, &workflow),
            moved("done", ClaimAfter::Ended)
        );
        for (status, stage) in [
            ("review", Stage::InReview),
            ("done", Stage::Merged),
            ("archived", Stage::Merged),
        ] {
            assert_eq!(Stage::of(&workflow, status, None), stage, "{status}");
        }

        workflow.statuses.truncate(3);
        assert_eq!(
            decided(&Event::Finish, &workflow),
            moved("review", ClaimAfter::Kept)
        );
    }
}
