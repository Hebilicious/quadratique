use saphyr::{LoadableYamlNode, Scalar, Yaml};

pub fn may_trigger_on_push(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return true;
    };
    let Ok(docs) = Yaml::load_from_str(text.strip_prefix('\u{feff}').unwrap_or(text)) else {
        return true;
    };
    let [doc] = docs.as_slice() else {
        return true;
    };
    let Some(root) = doc.as_mapping() else {
        return true;
    };
    let Some((_, on)) = root.iter().find(|(key, _)| {
        key.as_str()
            .is_some_and(|name| name.eq_ignore_ascii_case("on"))
    }) else {
        return true;
    };
    match on {
        Yaml::Value(Scalar::String(event)) => event.eq_ignore_ascii_case("push"),
        Yaml::Sequence(events) if !events.is_empty() => events.iter().any(|event| {
            event
                .as_str()
                .is_none_or(|name| name.eq_ignore_ascii_case("push"))
        }),
        Yaml::Mapping(events) if !events.is_empty() => events.keys().any(|key| {
            key.as_str()
                .is_none_or(|name| name == "<<" || name.eq_ignore_ascii_case("push"))
        }),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::may_trigger_on_push;

    fn triggers(yaml: &str) -> bool {
        may_trigger_on_push(yaml.as_bytes())
    }

    #[test]
    fn push_triggers_in_string_sequence_and_mapping_forms() {
        assert!(triggers("on: push\n"));
        assert!(triggers("on: [pull_request, push]\n"));
        assert!(triggers("\"on\": push\n"));
        assert!(triggers("'on': [push]\n"));
        assert!(triggers("ON: PUSH\n"));
        assert!(triggers("\u{feff}on: push\n"));
        assert!(triggers("on:\n  push:\n"));
        assert!(triggers("on:\n  push:\n    branches: [main]\n"));
    }

    #[test]
    fn non_push_workflows_do_not_trigger() {
        assert!(!triggers("on: workflow_dispatch\n"));
        assert!(!triggers("on: pull_request\n"));
        assert!(!triggers("on: schedule\n"));
        assert!(!triggers("on: release\n"));
        assert!(!triggers(
            "on: [workflow_dispatch, pull_request, release]\n"
        ));
        assert!(!triggers("\"on\": workflow_dispatch\n"));
        assert!(!triggers(
            "name: Dalari\non:\n  workflow_dispatch:\n  pull_request:\n    branches: [main]\n  schedule:\n    - cron: '0 0 * * *'\n  release:\n    types: [published]\n"
        ));
    }

    #[test]
    fn malformed_or_ambiguous_workflows_fail_safe() {
        assert!(may_trigger_on_push(b"\xff\xfe"));
        assert!(triggers(""));
        assert!(triggers("# just a comment\n"));
        assert!(triggers("on: [push\n"));
        assert!(triggers("- push\n"));
        assert!(triggers("name: missing on\njobs: {}\n"));
        assert!(triggers("true: workflow_dispatch\n"));
        assert!(triggers("on: []\n"));
        assert!(triggers("on: {}\n"));
        assert!(triggers("on: [workflow_dispatch, 123]\n"));
        assert!(triggers("on:\n  <<: *other\n  workflow_dispatch: {}\n"));
        assert!(triggers("---\non: workflow_dispatch\n---\non: push\n"));
    }
}
