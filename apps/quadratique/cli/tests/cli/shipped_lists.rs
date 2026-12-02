//! The digest lists of `src/shipped.rs` against the earlier skill texts kept as fixtures. This
//! lives in the integration tests because the fixtures are not part of the packaged crate.

use std::collections::BTreeSet;
use std::path::Path;

use crate::shipped::{SKILL_MD, digest};

const SKILL: &str = include_str!("../../../skill/quadratique/SKILL.md");

/// The digests of `file` in every fixture folder named `<build>-<commit>`.
fn fixtures(build: &str, file: &str) -> BTreeSet<String> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/skill");
    std::fs::read_dir(&folder)
        .expect("the fixtures of earlier skill texts")
        .map(|entry| entry.expect("a fixture").path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.rsplit_once('-'))
                .is_some_and(|(name, _)| name == build)
        })
        .map(|path| digest(&std::fs::read(path.join(file)).expect("a fixture file")))
        .collect()
}

fn listed(digests: &[&str]) -> BTreeSet<String> {
    digests.iter().map(|digest| (*digest).to_owned()).collect()
}

#[test]
fn skill_md_lists_exactly_the_texts_kept_as_fixtures_and_the_current_text() {
    let expected =
        &fixtures("quadratique", "SKILL.md") | &BTreeSet::from([digest(SKILL.as_bytes())]);
    assert_eq!(
        listed(SKILL_MD),
        expected,
        "SKILL_MD must list the digest of each fixture text and of the current text, and nothing else"
    );
}
