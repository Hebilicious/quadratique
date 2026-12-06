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
/// a2b41e9 (QUA-101), 607e12c (QUA-104), a1dba81 (QUA-105), 171db1b (QUA-103), 4d5f1d5 (QUA-100), 70edd58
/// (QUA-99), and the text of QUA-141.
pub const SKILL_MD: &[&str] = &[
    "fab0cd822aae542fe583f3ded982e56a7f00a651b662539cff800df8416ae0aa",
    "436608de203dc8c8fb0704c8ac70ca3fad2fc7bf04a7b5055072bb9c70322f2b",
    "a1a05f7f68d80c7adf4cfaa5d37877d42a60715f61212c5050935cfb76bc7a21",
    "3c07040a22b65572f0bb7e63494b6ac6b3d79a09785b8794935596136f432616",
    "1ef8092a26716c8a466e7a1bf332e0424a3f29f7f9540c699b530d2272a39942",
    "0ff8156c178f3e82508b380c93583bf73647b48d58b77c58ac422e6573f3e747",
    "4999d96a0a48372b5e0b9b25583ceadbaa7c93fefbe9b46ac4b951c40060436c",
    "e987d7a7c0e75390faec786a4db988803aa62c91715da1bd2568ac2fe27074a8",
    "74f79e18ef3889b17cce5a3f01b885c6649b44677eddf0fa7494e966ca90b901",
    "77ba5e1bbb9a854bdd5d09b53fb6a7213e98ee39e6bdd3f0cd3a72d1022974cc",
    "a516deff016d444b7f2448adba08f87560fdf89915510bb6a43ff4b9aaa8e03b",
    "962a0c9eb1cf081f828dd08c9036607aedd6b20aff3d8eec880232b9285f9242",
    "c055e9ce2511a3a65d98e42ea9a8e596ca40158db2fced24d30d0eb202283910",
    "98dae9ad00c8494e24f2dc51b26dcaceabe9b2e27efc0f111fde7cd345e88321",
    "9f3cf9bc98a54d413d9d360d1e4aef852b120e59e0e01b200f7538479fd49182",
];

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
    use super::{SKILL_MD, digest};

    const SKILL: &str = include_str!("skill/SKILL.md");
    #[test]
    fn the_text_this_build_writes_is_listed() {
        let digest = digest(SKILL.as_bytes());
        assert!(
            SKILL_MD.contains(&digest.as_str()),
            "The skill text changed: add \"{digest}\" at the end of SKILL_MD in apps/quadratique/cli/src/shipped.rs, and keep the previous text in apps/quadratique/cli/tests/fixtures/skill/quadratique-<commit>/."
        );
    }
}
