pub mod app;
pub mod auth;
#[rustfmt::skip]
#[allow(clippy::large_enum_variant)]
#[path = "catalog.generated.rs"]
pub mod catalog;
pub mod domain;
pub mod forge;
pub mod git;
pub mod hosted;
pub mod store;

/// A path as a person types it in a POSIX shell.
pub fn shell_word(path: &str) -> String {
    if path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
    {
        path.to_owned()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}
