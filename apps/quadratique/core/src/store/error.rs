use std::fmt;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Project,
    Issue,
    View,
    Session,
    Notification,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Kind::Project => "project",
            Kind::Issue => "issue",
            Kind::View => "view",
            Kind::Session => "session",
            Kind::Notification => "notification",
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the database engine failed: {0}")]
    Engine(String),
    #[error(
        "found an unmigrated doltlite store at {} and no SQLite store at {}.\n\
         Install the one-time migrator (`cargo install quadratique-migrate-doltlite`), then migrate with:\n  \
         quadratique-migrate-doltlite {} bundle.jsonl && quadratique store import bundle.jsonl\n\
         ({} stays untouched as a backup.)",
        old_path.display(),
        target_path.display(),
        crate::shell_word(&old_path.display().to_string()),
        old_path.display(),
    )]
    UnmigratedDoltlite {
        old_path: PathBuf,
        target_path: PathBuf,
    },
    #[error(
        "the store file {} is damaged or is not a Quadratique store ({reason}). Stop the server, check that it stopped, and copy a backup over the file: see \"Backups\" in Quadratique's README.",
        path.display()
    )]
    Damaged { path: PathBuf, reason: String },
    #[error(
        "the store file {} has schema version {found}, and this binary knows versions up to {known}. Nothing was written: install a newer binary.",
        path.display()
    )]
    NewerStore {
        path: PathBuf,
        found: i64,
        known: i64,
    },
    #[error("refusing a database inside the git working tree at {}", .0.display())]
    InsideGitWorkTree(PathBuf),
    #[error("cannot use the database path: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid author: {0}")]
    InvalidAuthor(String),
    #[error("invalid JSON for {what}: {message}")]
    InvalidJson { what: &'static str, message: String },
    #[error("invalid time {0:?}")]
    InvalidTime(String),
    #[error("no single commit has the hash {0}")]
    UnknownCommit(String),
    #[error("the cursor does not belong to this listing")]
    BadCursor,
    #[error("no {kind} {id}")]
    NotFound { kind: Kind, id: String },
    #[error("the project key {0} is reserved")]
    KeyReserved(String),
    #[error("the repository is bound to the project {0}")]
    RepositoryBound(String),
    #[error("the event log or bundle is corrupt: {0}")]
    Corrupt(String),
    #[error("invalid bundle: {0}")]
    Bundle(String),
    #[error("store already exists at {} (pass --force to replace it)", .0.display())]
    StoreExists(PathBuf),
    #[error("the store stopped before it answered: it closed, or the work panicked")]
    Closed,
}
