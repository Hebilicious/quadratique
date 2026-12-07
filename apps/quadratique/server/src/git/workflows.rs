use saphyr::{LoadableYamlNode, Mapping, Scalar, Yaml};

pub fn may_trigger_on_push(bytes: &[u8], branch: &str) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return true;
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Ok(docs) = Yaml::load_from_str(text) else {
        return true;
    };
    let [doc] = docs.as_slice() else {
        return true;
    };
    let Some(root) = doc.as_mapping() else {
        return true;
    };
    let Ok(Some(on)) = mapping_get_ci(root, "on") else {
        return true;
    };
    on_triggers_push(on, branch)
}

fn mapping_get_ci<'a>(map: &'a Mapping<'a>, wanted: &str) -> Result<Option<&'a Yaml<'a>>, ()> {
    let mut found = None;
    for (key, value) in map {
        let Some(name) = key.as_str() else {
            return Err(());
        };
        if name == "<<" {
            return Err(());
        }
        if name.eq_ignore_ascii_case(wanted) {
            if found.is_some() {
                return Err(());
            }
            found = Some(value);
        }
    }
    Ok(found)
}

fn on_triggers_push(on: &Yaml<'_>, branch: &str) -> bool {
    match on {
        Yaml::Value(Scalar::String(event)) => event.eq_ignore_ascii_case("push"),
        Yaml::Sequence(events) if !events.is_empty() => events.iter().any(|event| {
            event
                .as_str()
                .is_none_or(|name| name.eq_ignore_ascii_case("push"))
        }),
        Yaml::Mapping(events) if !events.is_empty() => match mapping_get_ci(events, "push") {
            Ok(Some(push)) => push_triggers_branch(push, branch),
            Ok(None) => false,
            Err(()) => true,
        },
        _ => true,
    }
}

fn push_triggers_branch(push: &Yaml<'_>, branch: &str) -> bool {
    match push {
        Yaml::Value(Scalar::Null) => true,
        Yaml::Mapping(filters) => push_filters_allow_branch(filters, branch),
        _ => true,
    }
}

fn push_filters_allow_branch(filters: &Mapping<'_>, branch: &str) -> bool {
    let mut branches = None;
    let mut branches_ignore = None;
    let mut tags = None;
    let mut tags_ignore = None;
    let mut paths = None;
    let mut paths_ignore = None;

    for (key, value) in filters {
        let Some(name) = key.as_str() else {
            return true;
        };
        if name.eq_ignore_ascii_case("branches") {
            if branches.replace(value).is_some() {
                return true;
            }
        } else if name.eq_ignore_ascii_case("branches-ignore") {
            if branches_ignore.replace(value).is_some() {
                return true;
            }
        } else if name.eq_ignore_ascii_case("tags") {
            if tags.replace(value).is_some() {
                return true;
            }
        } else if name.eq_ignore_ascii_case("tags-ignore") {
            if tags_ignore.replace(value).is_some() {
                return true;
            }
        } else if name.eq_ignore_ascii_case("paths") {
            if paths.replace(value).is_some() {
                return true;
            }
        } else if name.eq_ignore_ascii_case("paths-ignore") {
            if paths_ignore.replace(value).is_some() {
                return true;
            }
        } else {
            return true;
        }
    }

    if (branches.is_some() && branches_ignore.is_some())
        || (tags.is_some() && tags_ignore.is_some())
        || (paths.is_some() && paths_ignore.is_some())
    {
        return true;
    }

    if tags
        .or(tags_ignore)
        .is_some_and(|list| pattern_list(list).is_none())
        || paths
            .or(paths_ignore)
            .is_some_and(|list| pattern_list(list).is_none())
    {
        return true;
    }

    if let Some(list) = branches {
        return matches_branch_filter(list, branch, false).unwrap_or(true);
    }
    if let Some(list) = branches_ignore {
        return matches_branch_filter(list, branch, true).unwrap_or(true);
    }
    if tags.is_some() || tags_ignore.is_some() {
        return false;
    }
    true
}

fn pattern_list<'a>(value: &'a Yaml<'a>) -> Option<Vec<&'a str>> {
    match value {
        Yaml::Value(Scalar::String(single)) if !single.is_empty() => Some(vec![single.as_ref()]),
        Yaml::Sequence(items) if !items.is_empty() => {
            let mut patterns = Vec::with_capacity(items.len());
            for item in items {
                let text = item.as_str().filter(|s| !s.is_empty())?;
                patterns.push(text);
            }
            Some(patterns)
        }
        _ => None,
    }
}

fn matches_branch_filter(value: &Yaml<'_>, branch: &str, ignore: bool) -> Option<bool> {
    let patterns = pattern_list(value)?;
    let mut has_positive = false;
    for raw in &patterns {
        if raw.contains(['?', '+', '[', ']', '\\']) {
            return None;
        }
        if raw.starts_with('!') {
            if ignore || raw.len() == 1 {
                return None;
            }
        } else {
            has_positive = true;
        }
    }
    if !has_positive {
        return None;
    }

    let mut matched = false;
    for raw in patterns {
        if let Some(negated) = raw.strip_prefix('!') {
            if glob_matches(negated, branch) {
                matched = false;
            }
        } else if glob_matches(raw, branch) {
            matched = true;
        }
    }
    Some(if ignore { !matched } else { matched })
}

#[derive(Clone, Copy)]
enum Token {
    Char(char),
    Star,
    DoubleStar,
}

fn glob_matches(pattern: &str, text: &str) -> bool {
    let mut tokens = Vec::with_capacity(pattern.len());
    let mut chars = pattern.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '*' {
            let mut double = false;
            while chars.peek() == Some(&'*') {
                chars.next();
                double = true;
            }
            tokens.push(if double {
                Token::DoubleStar
            } else {
                Token::Star
            });
        } else {
            tokens.push(Token::Char(ch));
        }
    }

    let text: Vec<char> = text.chars().collect();
    let n = text.len();
    let mut dp = vec![false; n + 1];
    dp[0] = true;
    for token in tokens {
        match token {
            Token::DoubleStar => {
                for i in 1..=n {
                    dp[i] = dp[i] || dp[i - 1];
                }
            }
            Token::Star => {
                for i in 1..=n {
                    if text[i - 1] != '/' {
                        dp[i] = dp[i] || dp[i - 1];
                    }
                }
            }
            Token::Char(expected) => {
                for i in (1..=n).rev() {
                    dp[i] = dp[i - 1] && text[i - 1] == expected;
                }
                dp[0] = false;
            }
        }
    }
    dp[n]
}

#[cfg(test)]
mod tests {
    use super::may_trigger_on_push;

    fn triggers(yaml: &str, branch: &str) -> bool {
        may_trigger_on_push(yaml.as_bytes(), branch)
    }

    #[test]
    fn string_and_sequence_forms_match_only_push() {
        assert!(triggers("on: push\n", "main"));
        assert!(triggers("on: [pull_request, push]\n", "main"));
        assert!(triggers("\"on\": push\n", "main"));
        assert!(triggers("'on': [push]\n", "main"));
        assert!(triggers("ON: PUSH\n", "main"));
        assert!(triggers("\u{feff}on: push\n", "main"));

        assert!(!triggers("on: workflow_dispatch\n", "main"));
        assert!(!triggers("on: pull_request\n", "main"));
        assert!(!triggers("on: schedule\n", "main"));
        assert!(!triggers("on: release\n", "main"));
        assert!(!triggers(
            "on: [workflow_dispatch, pull_request, release]\n",
            "main"
        ));
        assert!(!triggers("\"on\": workflow_dispatch\n", "main"));
    }

    #[test]
    fn mapping_form_without_push_does_not_trigger_on_push() {
        let manual = r#"
name: Dalari
on:
  workflow_dispatch:
  pull_request:
    branches: [main]
  schedule:
    - cron: '0 0 * * *'
  release:
    types: [published]
jobs:
  run:
    runs-on: ubuntu-latest
"#;
        assert!(!triggers(manual, "main"));
    }

    #[test]
    fn mapping_form_with_unfiltered_or_path_filtered_push_triggers() {
        assert!(triggers("on:\n  push:\n", "main"));
        assert!(triggers("on:\n  push: {}\n", "main"));
        assert!(triggers("on:\n  push: null\n", "main"));
        assert!(triggers("on:\n  push:\n    paths: ['src/**']\n", "main"));
        assert!(triggers(
            "on:\n  push:\n    paths-ignore: ['docs/**']\n",
            "main"
        ));
    }

    #[test]
    fn push_branches_filter_respects_globs_and_negations_in_order() {
        let exact = "on:\n  push:\n    branches: [main]\n";
        assert!(triggers(exact, "main"));
        assert!(!triggers(exact, "develop"));
        assert!(!triggers(exact, "MAIN"));

        let single_star = "on:\n  push:\n    branches: ['releases/*']\n";
        assert!(!triggers(single_star, "main"));
        assert!(triggers(single_star, "releases/v1"));
        assert!(!triggers(single_star, "releases/v1/hotfix"));

        let double_star = "on:\n  push:\n    branches: ['releases/**']\n";
        assert!(!triggers(double_star, "main"));
        assert!(!triggers(double_star, "releases"));
        assert!(triggers(double_star, "releases/v1"));
        assert!(triggers(double_star, "releases/v1/hotfix"));

        let negated = "on:\n  push:\n    branches:\n      - '**'\n      - '!main'\n";
        assert!(!triggers(negated, "main"));
        assert!(triggers(negated, "develop"));

        let re_included = "on:\n  push:\n    branches:\n      - '**'\n      - '!release/*'\n      - 'release/main'\n";
        assert!(triggers(re_included, "release/main"));
        assert!(!triggers(re_included, "release/other"));

        let scalar_branch = "on:\n  push:\n    branches: release\n";
        assert!(!triggers(scalar_branch, "main"));
        assert!(triggers(scalar_branch, "release"));
    }

    #[test]
    fn push_branches_ignore_filter_excludes_matching_branches() {
        let ignore_main = "on:\n  push:\n    branches-ignore: [main]\n";
        assert!(!triggers(ignore_main, "main"));
        assert!(triggers(ignore_main, "develop"));

        let ignore_releases = "on:\n  push:\n    branches-ignore: ['release/**']\n";
        assert!(triggers(ignore_releases, "main"));
        assert!(!triggers(ignore_releases, "release/1/0"));
    }

    #[test]
    fn tag_only_push_workflows_do_not_trigger_on_branch_pushes() {
        assert!(!triggers("on:\n  push:\n    tags: ['v*']\n", "main"));
        assert!(!triggers(
            "on:\n  push:\n    tags-ignore: ['*-rc*']\n",
            "main"
        ));
        assert!(triggers(
            "on:\n  push:\n    branches: [main]\n    tags: ['v*']\n",
            "main"
        ));
        assert!(!triggers(
            "on:\n  push:\n    branches: [release]\n    tags: ['v*']\n",
            "main"
        ));
    }

    #[test]
    fn malformed_or_ambiguous_workflows_fail_safe() {
        assert!(may_trigger_on_push(b"\xff\xfe", "main"));
        assert!(triggers("", "main"));
        assert!(triggers("# just a comment\n", "main"));
        assert!(triggers("on: [push\n", "main"));
        assert!(triggers("- push\n", "main"));
        assert!(triggers("name: missing on\njobs: {}\n", "main"));
        assert!(triggers("true: workflow_dispatch\n", "main"));
        assert!(triggers("on: []\n", "main"));
        assert!(triggers("on: {}\n", "main"));
        assert!(triggers("on: [workflow_dispatch, 123]\n", "main"));
        assert!(triggers("on:\n  push: invalid\n", "main"));
        assert!(triggers("on:\n  push:\n    branches: []\n", "main"));
        assert!(triggers(
            "on:\n  push:\n    branches: ['!develop']\n",
            "main"
        ));
        assert!(triggers(
            "on:\n  push:\n    branches: [release]\n    branches-ignore: [other]\n",
            "main"
        ));
        assert!(triggers(
            "on:\n  push:\n    branches: ['release-[0-9]']\n",
            "main"
        ));
        assert!(triggers("on:\n  push:\n    branches: ['main?']\n", "main"));
        assert!(triggers(
            "on:\n  push:\n    branches-ignore: ['**', '!main']\n",
            "develop"
        ));
        assert!(triggers(
            "on:\n  push:\n    unknown_filter: [release]\n",
            "main"
        ));
        assert!(triggers("on:\n  push:\n    tags: []\n", "main"));
        assert!(triggers(
            "on:\n  <<: *other\n  workflow_dispatch: {}\n",
            "main"
        ));
        assert!(triggers(
            "---\non: workflow_dispatch\n---\non: push\n",
            "main"
        ));
    }
}
