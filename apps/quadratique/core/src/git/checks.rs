#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Unknown,
    Checks(Vec<Check>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub state: State,
    pub url: Option<String>,
    pub from_actions: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Passed,
    Failed,
    Running,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Passed { commit: String, checks: Vec<Check> },
    Failed { commit: String, checks: Vec<Check> },
    Waiting { running: bool },
}

impl Verdict {
    /// GitHub has no answer that says a commit will get no checks: GitHub Actions makes its check
    /// runs some seconds after the push.
    pub fn of(commit: String, found: Found, expects_actions: bool) -> Verdict {
        let Found::Checks(checks) = found else {
            return Verdict::Waiting { running: false };
        };
        let failed: Vec<Check> = checks
            .iter()
            .filter(|check| check.state == State::Failed)
            .cloned()
            .collect();
        if !failed.is_empty() {
            Verdict::Failed {
                commit,
                checks: failed,
            }
        } else if checks.iter().any(|check| check.state == State::Running) {
            Verdict::Waiting { running: true }
        } else if expects_actions && !checks.iter().any(|check| check.from_actions) {
            Verdict::Waiting { running: false }
        } else {
            Verdict::Passed { commit, checks }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: &str = "c0ffee";

    fn passed(checks: Vec<Check>) -> Verdict {
        Verdict::Passed {
            commit: C.into(),
            checks,
        }
    }

    fn failed_on(checks: Vec<Check>) -> Verdict {
        Verdict::Failed {
            commit: C.into(),
            checks,
        }
    }

    fn check(name: &str, state: State) -> Check {
        Check {
            name: name.into(),
            state,
            url: None,
            from_actions: true,
        }
    }

    #[test]
    fn a_commit_without_checks_passes_only_when_it_has_no_workflows() {
        assert_eq!(
            Verdict::of(C.into(), Found::Checks(vec![]), false),
            passed(vec![])
        );
        assert_eq!(
            Verdict::of(C.into(), Found::Checks(vec![]), true),
            Verdict::Waiting { running: false }
        );
    }

    #[test]
    fn a_commit_with_workflows_waits_for_a_run_of_github_actions() {
        let other_app = Check {
            from_actions: false,
            ..check("Workers Builds", State::Passed)
        };
        assert_eq!(
            Verdict::of(C.into(), Found::Checks(vec![other_app.clone()]), true),
            Verdict::Waiting { running: false }
        );
        let both = vec![other_app, check("ci", State::Passed)];
        assert_eq!(
            Verdict::of(C.into(), Found::Checks(both.clone()), true),
            passed(both)
        );
    }

    #[test]
    fn one_failed_check_fails_even_while_others_run() {
        let failed = Check {
            from_actions: false,
            ..check("deploy", State::Failed)
        };
        let verdict = Verdict::of(C.into(), Found::Checks(vec![failed.clone()]), true);
        assert_eq!(verdict, failed_on(vec![failed.clone()]));
        let verdict = Verdict::of(
            C.into(),
            Found::Checks(vec![check("lint", State::Running), failed.clone()]),
            true,
        );
        assert_eq!(verdict, failed_on(vec![failed]));
    }

    #[test]
    fn a_running_check_or_an_unknown_commit_waits() {
        let running = Found::Checks(vec![
            check("lint", State::Passed),
            check("test", State::Running),
        ]);
        assert_eq!(
            Verdict::of(C.into(), running, true),
            Verdict::Waiting { running: true }
        );
        assert_eq!(
            Verdict::of(C.into(), Found::Unknown, false),
            Verdict::Waiting { running: false }
        );
    }
}
