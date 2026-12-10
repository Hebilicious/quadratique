use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures::future::BoxFuture;
use quadratique_core::app::{CredentialCreateError, CredentialStore};
use quadratique_core::auth::{format_utc_seconds, hash_secret, random_secret};
use serde::{Deserialize, Serialize};

use crate::domain::FIXED_ACTOR_NAMES;

pub use quadratique_core::app::Token;

pub const CREDENTIALS_FILE: &str = "credentials.json";
const VALUE_PREFIX: &str = "qdt_";
const RANDOM_BYTES: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum CredentialsError {
    #[error("{} cannot be read: {source}", path.display())]
    Unreadable {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(
        "{} is not a credentials file ({problem}): restore a copy of it, or move it away to start with no tokens",
        path.display()
    )]
    Damaged { path: PathBuf, problem: String },
}

impl CredentialStore for Credentials {
    fn create<'a>(
        &'a self,
        label: &'a str,
        file: &'a str,
    ) -> BoxFuture<'a, Result<Token, CredentialCreateError>> {
        let credentials = self.clone();
        let label = label.to_owned();
        let file = PathBuf::from(file);
        Box::pin(run_blocking(
            move || credentials.create(&label, &file),
            |error| CredentialCreateError::Io(error.to_string()),
        ))
    }

    fn list(&self) -> BoxFuture<'_, Result<Vec<Token>, String>> {
        Box::pin(std::future::ready(Ok(self.list())))
    }

    fn revoke<'a>(&'a self, label: &'a str) -> BoxFuture<'a, Result<bool, String>> {
        let credentials = self.clone();
        let label = label.to_owned();
        Box::pin(run_blocking(
            move || {
                credentials
                    .revoke(&label)
                    .map_err(|error| error.to_string())
            },
            |error| error.to_string(),
        ))
    }
}

async fn run_blocking<T, E>(
    work: impl FnOnce() -> Result<T, E> + Send + 'static,
    join_error: impl FnOnce(tokio::task::JoinError) -> E,
) -> Result<T, E>
where
    T: Send + 'static,
    E: Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(join_error)?
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Verifier {
    label: String,
    sha256: String,
    created: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    tokens: Vec<Verifier>,
}

/// The live verifiers of agent tokens. A change writes a new `credentials.json` beside the old one and renames it over
/// the old one, under one lock. The rename is the commit: a failure before it changes neither the file nor memory;
/// once it succeeds, memory takes the change and the call succeeds, and a failed sync of the folder is only reported.
#[derive(Clone)]
pub struct Credentials {
    path: PathBuf,
    live: Arc<Mutex<Vec<Verifier>>>,
    disk: Disk,
    _held: Option<Arc<dyn Send + Sync>>,
}

/// The steps of a whole write of `credentials.json` that a test can make fail.
#[derive(Clone)]
struct Disk {
    rename: fn(&Path, &Path) -> std::io::Result<()>,
    sync_folder: fn(&Path) -> std::io::Result<()>,
    report: Report,
}

type Report = Arc<dyn Fn(&Path, &std::io::Error) + Send + Sync>;

impl Default for Disk {
    fn default() -> Disk {
        Disk {
            rename: |from, to| std::fs::rename(from, to),
            sync_folder: |folder| File::open(folder)?.sync_all(),
            report: Arc::new(|folder, error| {
                eprintln!(
                    "quadratique server: {} is written, but its folder {} could not be synced ({error}); a crash now may lose the change",
                    CREDENTIALS_FILE,
                    folder.display()
                );
            }),
        }
    }
}

impl Credentials {
    pub fn open(path: PathBuf) -> Result<Credentials, CredentialsError> {
        let stored = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Stored>(&bytes).map_err(|error| {
                CredentialsError::Damaged {
                    path: path.clone(),
                    problem: error.to_string(),
                }
            })?,
            Err(error) if error.kind() == ErrorKind::NotFound => Stored::default(),
            Err(source) => return Err(CredentialsError::Unreadable { path, source }),
        };
        Ok(Credentials {
            path,
            live: Arc::new(Mutex::new(stored.tokens)),
            disk: Disk::default(),
            _held: None,
        })
    }

    /// Keeps `held` until every copy is gone, the last one in a write that a shutdown left running, so the server's
    /// home lock outlives any write of `credentials.json`.
    pub fn holding(self, held: impl Send + Sync + 'static) -> Credentials {
        Credentials {
            _held: Some(Arc::new(held)),
            ..self
        }
    }

    pub fn create(&self, label: &str, file: &Path) -> Result<Token, CredentialCreateError> {
        validate_token_file(self.path.parent(), file)?;
        let mut live = self.live();
        if FIXED_ACTOR_NAMES.contains(&label) || live.iter().any(|verifier| verifier.label == label)
        {
            return Err(CredentialCreateError::LabelTaken);
        }
        let (value, guard) = create_token_file(file)?;
        let token = Token {
            label: label.to_owned(),
            created: format_utc_seconds(jiff::Timestamp::now()),
        };
        let mut tokens = live.clone();
        tokens.push(Verifier {
            label: token.label.clone(),
            sha256: hash_secret(&value),
            created: token.created.clone(),
        });
        if let Err(error) = self.write_whole(&tokens) {
            return Err(CredentialCreateError::Io(error.to_string()));
        }
        guard.keep();
        *live = tokens;
        Ok(token)
    }

    pub fn list(&self) -> Vec<Token> {
        self.live()
            .iter()
            .map(|verifier| Token {
                label: verifier.label.clone(),
                created: verifier.created.clone(),
            })
            .collect()
    }

    /// Whether a token had the label. A label that no token has changes nothing, not even the file.
    pub fn revoke(&self, label: &str) -> std::io::Result<bool> {
        let mut live = self.live();
        let tokens: Vec<Verifier> = live
            .iter()
            .filter(|verifier| verifier.label != label)
            .cloned()
            .collect();
        if tokens.len() == live.len() {
            return Ok(false);
        }
        self.write_whole(&tokens)?;
        *live = tokens;
        Ok(true)
    }

    /// The label of the live token whose value this is, from memory alone.
    pub fn label_of(&self, value: &str) -> Option<String> {
        let wanted = hash_secret(value);
        self.live()
            .iter()
            .find(|verifier| verifier.sha256 == wanted)
            .map(|verifier| verifier.label.clone())
    }

    fn write_whole(&self, tokens: &[Verifier]) -> std::io::Result<()> {
        let partial = self.path.with_extension("json.partial");
        prepare(&partial, tokens)
            .and_then(|()| (self.disk.rename)(&partial, &self.path))
            .map_err(|error| naming(&self.path, error))?;
        if let Some(folder) = self.path.parent()
            && let Err(error) = (self.disk.sync_folder)(folder)
        {
            (self.disk.report)(folder, &error);
        }
        Ok(())
    }

    fn live(&self) -> MutexGuard<'_, Vec<Verifier>> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) fn is_in_folder(folder: &Path, file: &Path) -> bool {
    let Ok(data_folder) = folder.canonicalize() else {
        return false;
    };
    let mut current = file.parent();
    while let Some(dir) = current {
        if let Ok(real_dir) = dir.canonicalize() {
            return real_dir.starts_with(&data_folder);
        }
        current = dir.parent();
    }
    false
}

pub(crate) fn validate_token_file(
    data_folder: Option<&Path>,
    file: &Path,
) -> Result<(), CredentialCreateError> {
    if !file.is_absolute() {
        return Err(CredentialCreateError::NotAbsolute);
    }
    if data_folder.is_some_and(|dir| is_in_folder(dir, file)) {
        return Err(CredentialCreateError::InDataFolder);
    }
    Ok(())
}

pub(crate) struct TokenFileGuard {
    path: Option<PathBuf>,
}

impl TokenFileGuard {
    pub(crate) fn keep(mut self) {
        self.path = None;
    }
}

impl Drop for TokenFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub(crate) fn create_token_file(
    file: &Path,
) -> Result<(String, TokenFileGuard), CredentialCreateError> {
    let value = new_value().map_err(|error| CredentialCreateError::Io(error.to_string()))?;
    let mut holder = match new_private_file(file) {
        Ok(holder) => holder,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            return Err(CredentialCreateError::FileExists);
        }
        Err(error) => return Err(CredentialCreateError::Io(naming(file, error).to_string())),
    };
    let guard = TokenFileGuard {
        path: Some(file.to_path_buf()),
    };
    write_all_synced(&mut holder, value.as_bytes())
        .map_err(|error| CredentialCreateError::Io(naming(file, error).to_string()))?;
    Ok((value, guard))
}

pub(crate) fn new_value() -> std::io::Result<String> {
    let secret = random_secret(RANDOM_BYTES).map_err(std::io::Error::other)?;
    Ok(format!("{VALUE_PREFIX}{secret}"))
}

pub(crate) fn naming(path: &Path, error: std::io::Error) -> std::io::Error {
    std::io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

fn prepare(partial: &Path, tokens: &[Verifier]) -> std::io::Result<()> {
    let text = serde_json::to_vec_pretty(&Stored {
        tokens: tokens.to_vec(),
    })?;
    match std::fs::remove_file(partial) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut file = new_private_file(partial)?;
    write_all_synced(&mut file, &text)
}

pub(crate) fn write_all_synced(file: &mut File, bytes: &[u8]) -> std::io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()
}

/// `create_new` is `O_CREAT | O_EXCL`: it fails on anything already at the path, a dangling symbolic link included.
pub(crate) fn new_private_file(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;

    use super::*;

    fn credentials(home: &Path) -> Credentials {
        let data_folder = home.join("data");
        std::fs::create_dir(&data_folder).expect("a data folder");
        Credentials::open(data_folder.join(CREDENTIALS_FILE)).expect("the credentials open")
    }

    fn text(path: &Path) -> String {
        path.display().to_string()
    }

    fn value_in(file: &Path) -> String {
        std::fs::read_to_string(file).expect("the token's file")
    }

    #[test]
    fn a_value_is_the_prefix_and_32_random_bytes_in_base64url() {
        let value = new_value().expect("a value");
        let encoded = value.strip_prefix(VALUE_PREFIX).expect("the prefix");
        let bytes = URL_SAFE_NO_PAD.decode(encoded).expect("base64url");
        assert_eq!(bytes.len(), RANDOM_BYTES);
        assert_ne!(new_value().expect("a value"), value);
    }

    #[test]
    fn a_value_that_no_live_token_has_answers_no_label() {
        let home = tempfile::tempdir().expect("a home");
        let file = home.path().join("token");
        let credentials = credentials(home.path());
        credentials.create("deploy", &file).expect("created");
        let other = format!("{}x", value_in(&file));
        assert_eq!(credentials.label_of(&other), None);
        assert_eq!(credentials.label_of(""), None);
    }

    fn failing(_: &Path) -> std::io::Result<()> {
        Err(std::io::Error::other("the disk refused"))
    }

    fn failing_rename(_: &Path, _: &Path) -> std::io::Result<()> {
        Err(std::io::Error::other("the disk refused"))
    }

    fn stored_labels(credentials: &Credentials) -> Vec<String> {
        let bytes = std::fs::read(&credentials.path).expect("credentials.json");
        let stored: Stored = serde_json::from_slice(&bytes).expect("a credentials file");
        stored
            .tokens
            .into_iter()
            .map(|verifier| verifier.label)
            .collect()
    }

    fn live_labels(credentials: &Credentials) -> Vec<String> {
        credentials
            .list()
            .into_iter()
            .map(|token| token.label)
            .collect()
    }

    #[test]
    fn a_failed_rename_changes_nothing() {
        let home = tempfile::tempdir().expect("a home");
        let mut credentials = credentials(home.path());
        credentials
            .create("kept", &home.path().join("kept"))
            .expect("created");
        credentials.disk.rename = failing_rename;
        let file = home.path().join("token");

        let created = credentials.create("deploy", &file);
        let revoked = credentials.revoke("kept");

        let Err(CredentialCreateError::Io(error)) = created else {
            panic!("not an input-output error: {created:?}");
        };
        assert!(error.contains(&text(&credentials.path)), "{error}");
        assert!(revoked.is_err(), "{revoked:?}");
        assert!(
            !file.exists(),
            "the token's file stayed after a failed create"
        );
        assert_eq!(live_labels(&credentials), ["kept"]);
        assert_eq!(stored_labels(&credentials), ["kept"]);
    }

    #[test]
    fn after_the_rename_a_failed_folder_sync_is_reported_and_the_change_holds() {
        let home = tempfile::tempdir().expect("a home");
        let mut credentials = credentials(home.path());
        credentials
            .create("kept", &home.path().join("kept"))
            .expect("created");
        let reports = Arc::new(Mutex::new(Vec::new()));
        credentials.disk.sync_folder = failing;
        let seen = Arc::clone(&reports);
        credentials.disk.report = Arc::new(move |folder: &Path, error: &std::io::Error| {
            seen.lock()
                .expect("the reports")
                .push(format!("{}: {error}", folder.display()));
        });
        let file = home.path().join("token");

        let created = credentials.create("deploy", &file);
        let revoked = credentials.revoke("kept");

        assert!(created.is_ok(), "{created:?}");
        assert!(matches!(revoked, Ok(true)), "{revoked:?}");
        assert!(
            file.exists(),
            "the token's file went after a committed create"
        );
        assert_eq!(live_labels(&credentials), ["deploy"]);
        assert_eq!(stored_labels(&credentials), ["deploy"]);
        assert_eq!(reports.lock().expect("the reports").len(), 2);
    }
}
