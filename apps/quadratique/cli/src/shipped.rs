//! The texts that builds of Quadratique wrote into a repository. `init` replaces a file that
//! holds one of them and keeps any other text, which a person wrote. A text is known by the
//! SHA-256 of its bytes, so the skill an agent reads carries no version marker.
//!
//! When a skill text changes, add the SHA-256 of the new text at the end of its list and keep the
//! previous text as a fixture in `tests/fixtures/skill/quadratique-<commit>/`: the test below and
//! `tests/cli/shipped_lists.rs` (which compares each list with the fixtures, outside the package)
//! fail until both are there. Never remove a digest: repositories keep the text of the build that
//! set them up.

use sha2::{Digest, Sha256};

/// `.agents/skills/quadratique/SKILL.md`, oldest first: 3b8a755, 57e4140, f4e2319, acbb941,
/// f0b3930 (QUA-30, pull request 20), 9104b31 (QUA-64 and QUA-66, `finish`), cc8051e (QUA-65),
/// and the text of QUA-101.
pub const SKILL_MD: &[&str] = &[
    "fab0cd822aae542fe583f3ded982e56a7f00a651b662539cff800df8416ae0aa",
    "436608de203dc8c8fb0704c8ac70ca3fad2fc7bf04a7b5055072bb9c70322f2b",
    "a1a05f7f68d80c7adf4cfaa5d37877d42a60715f61212c5050935cfb76bc7a21",
    "3c07040a22b65572f0bb7e63494b6ac6b3d79a09785b8794935596136f432616",
    "1ef8092a26716c8a466e7a1bf332e0424a3f29f7f9540c699b530d2272a39942",
    "0ff8156c178f3e82508b380c93583bf73647b48d58b77c58ac422e6573f3e747",
    "4999d96a0a48372b5e0b9b25583ceadbaa7c93fefbe9b46ac4b951c40060436c",
    "e987d7a7c0e75390faec786a4db988803aa62c91715da1bd2568ac2fe27074a8",
];

/// `.agents/skills/quadratique/planning.md`, oldest first: 3b8a755.
pub const PLANNING_MD: &[&str] =
    &["14caf7c768e7217cbd0302598f0cb18c943ad42fa06f8b337b53d2cf84c8cd12"];

pub fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn is_listed(bytes: &[u8], digests: &[&str]) -> bool {
    let digest = digest(bytes);
    digests.contains(&digest.as_str())
}

#[cfg(test)]
mod tests {
    use super::{PLANNING_MD, SKILL_MD, digest};

    const SKILL: &str = include_str!("skill/SKILL.md");
    const PLANNING: &str = include_str!("skill/planning.md");
    #[test]
    fn the_text_this_build_writes_is_listed() {
        for (name, text, digests) in [
            ("SKILL_MD", SKILL, SKILL_MD),
            ("PLANNING_MD", PLANNING, PLANNING_MD),
        ] {
            let digest = digest(text.as_bytes());
            assert!(
                digests.contains(&digest.as_str()),
                "The skill text changed: add \"{digest}\" at the end of {name} in apps/quadratique/cli/src/shipped.rs, and keep the previous text in apps/quadratique/cli/tests/fixtures/skill/quadratique-<commit>/."
            );
        }
    }
}
