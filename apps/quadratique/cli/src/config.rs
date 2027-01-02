use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use http::Uri;
use quadratique_server::auth::csrf::parse_https_or_loopback_uri;
use quadratique_server::auth::hex_lower;
use quadratique_server::git::remote::normalize_remote;
use quadratique_server::home::{create_private, write_atomically};
use serde::{Deserialize, Serialize};

const CONFIG_DIR_NAME: &str = "quadratique";
const MACHINE_ID_FILE: &str = "machine-id";
const WORKSPACES_FILE: &str = "workspaces.json";
const MAX_MACHINE_ID_LEN: usize = 128;

pub const WORKSPACE_ENV: &str = "QUADRATIQUE_WORKSPACE";
pub const TOKEN_ENV: &str = "QUADRATIQUE_TOKEN";

#[derive(Debug)]
pub enum ConfigError {
    NoConfigDir,
    UnsafePath {
        path: PathBuf,
        reason: String,
    },
    InvalidUrl(String),
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
    Malformed {
        path: PathBuf,
        reason: String,
    },
    MissingCredentials {
        url: String,
    },
    AmbiguousRemote {
        remote: String,
        workspaces: Vec<String>,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::NoConfigDir => write!(
                f,
                "No configuration directory is set: set XDG_CONFIG_HOME or HOME."
            ),
            ConfigError::UnsafePath { path, reason } => {
                write!(f, "{} is not safe to use: {reason}", path.display())
            }
            ConfigError::InvalidUrl(msg) => f.write_str(msg),
            ConfigError::Io { path, error } => {
                write!(f, "{}: {error}", path.display())
            }
            ConfigError::Malformed { path, reason } => {
                write!(f, "{} is malformed JSON: {reason}", path.display())
            }
            ConfigError::MissingCredentials { url } => write!(
                f,
                "No saved credentials for workspace {url}. Run `quadratique login --url {url}`, or set {TOKEN_ENV}."
            ),
            ConfigError::AmbiguousRemote { remote, workspaces } => write!(
                f,
                "Canonical remote {remote} matches multiple saved workspaces ({}). Set {WORKSPACE_ENV} to choose one.",
                workspaces.join(", ")
            ),
        }
    }
}

impl std::error::Error for ConfigError {}

impl From<std::io::Error> for ConfigError {
    fn from(error: std::io::Error) -> Self {
        ConfigError::Io {
            path: PathBuf::new(),
            error,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspacesFile {
    #[serde(default)]
    pub workspaces: BTreeMap<String, WorkspaceEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEntry {
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default)]
    pub remotes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteWorkspace {
    pub url: String,
    pub token: String,
}

fn non_empty_env(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}

pub fn config_dir() -> Result<PathBuf, ConfigError> {
    let base = if let Some(xdg) = non_empty_env("XDG_CONFIG_HOME") {
        std::path::absolute(xdg)?
    } else if cfg!(windows) {
        let appdata = non_empty_env("APPDATA")
            .or_else(|| non_empty_env("LOCALAPPDATA"))
            .ok_or(ConfigError::NoConfigDir)?;
        std::path::absolute(appdata)?
    } else {
        let home = non_empty_env("HOME").ok_or(ConfigError::NoConfigDir)?;
        std::path::absolute(home)?.join(".config")
    };
    Ok(base.join(CONFIG_DIR_NAME))
}

pub fn normalize_workspace_url(raw: &str) -> Result<String, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains(['?', '#'])
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(ConfigError::InvalidUrl(format!(
            "Invalid workspace URL {raw:?}: expected an https:// URL without query or fragment."
        )));
    }
    let uri: Uri = trimmed.parse().map_err(|error| {
        ConfigError::InvalidUrl(format!("Invalid workspace URL {raw:?}: {error}."))
    })?;
    let (secure, unbracketed, port) =
        parse_https_or_loopback_uri(&uri).map_err(ConfigError::InvalidUrl)?;
    let host_part = if unbracketed.contains(':') {
        format!("[{unbracketed}]")
    } else {
        unbracketed
    };
    let default_port = if secure { 443 } else { 80 };
    let port_part = if port == default_port {
        String::new()
    } else {
        format!(":{port}")
    };
    let scheme = if secure { "https" } else { "http" };
    let path = uri.path().trim_end_matches('/');
    Ok(format!("{scheme}://{host_part}{port_part}{path}"))
}

pub fn read_machine_id() -> Option<String> {
    let dir = config_dir().ok()?;
    read_machine_id_in(&dir)
}

pub fn ensure_machine_id() -> Option<String> {
    let dir = config_dir().ok()?;
    ensure_machine_id_in(&dir)
}

pub fn read_machine_id_in(dir: &Path) -> Option<String> {
    if !existing_private_dir(dir).ok()? {
        return None;
    }
    let path = dir.join(MACHINE_ID_FILE);
    let raw = read_regular_file(&path).ok()??;
    let id = raw.trim();
    valid_machine_id(id).then(|| id.to_owned())
}

pub fn ensure_machine_id_in(dir: &Path) -> Option<String> {
    if let Some(existing) = read_machine_id_in(dir) {
        return Some(existing);
    }
    ensure_private_dir(dir).ok()?;
    let path = dir.join(MACHINE_ID_FILE);
    ensure_regular_if_present(&path).ok()?;
    let id = generate_machine_id()?;
    let content = format!("{id}\n");
    let mut nonce = [0u8; 8];
    getrandom::fill(&mut nonce).ok()?;
    let tmp = dir.join(format!(".machine-id.tmp.{}", hex_lower(&nonce)));
    let mut file = create_private(&tmp).ok()?;
    if file
        .write_all(content.as_bytes())
        .and_then(|()| file.sync_all())
        .is_err()
    {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    drop(file);
    let linked = std::fs::hard_link(&tmp, &path);
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => Some(id),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            if let Some(existing) = read_machine_id_in(dir) {
                return Some(existing);
            }
            if matches!(read_regular_file(&path), Ok(Some(_)))
                && write_atomically(&path, content.as_bytes()).is_ok()
            {
                return Some(id);
            }
            None
        }
        Err(_) => None,
    }
}

pub fn load_workspaces_in(dir: &Path) -> Result<WorkspacesFile, ConfigError> {
    if !existing_private_dir(dir)? {
        return Ok(WorkspacesFile::default());
    }
    let path = dir.join(WORKSPACES_FILE);
    let Some(raw) = read_regular_file(&path)? else {
        return Ok(WorkspacesFile::default());
    };
    serde_json::from_str(&raw).map_err(|error| ConfigError::Malformed {
        path,
        reason: error.to_string(),
    })
}

pub fn save_workspace(url: &str, entry: WorkspaceEntry) -> Result<PathBuf, ConfigError> {
    let dir = config_dir()?;
    save_workspace_in(&dir, url, entry)
}

fn mutate_workspaces_in(
    dir: &Path,
    url: &str,
    mutate: impl FnOnce(&mut BTreeMap<String, WorkspaceEntry>, String) -> bool,
) -> Result<PathBuf, ConfigError> {
    let normalized = normalize_workspace_url(url)?;
    ensure_private_dir(dir)?;
    let path = dir.join(WORKSPACES_FILE);
    ensure_regular_if_present(&path)?;
    let mut stored = load_workspaces_in(dir)?;
    if !mutate(&mut stored.workspaces, normalized) {
        return Ok(path);
    }
    let bytes = serde_json::to_vec_pretty(&stored).map_err(|error| ConfigError::Malformed {
        path: path.clone(),
        reason: error.to_string(),
    })?;
    write_atomically(&path, &bytes).map_err(|error| ConfigError::Io {
        path: path.clone(),
        error,
    })?;
    Ok(path)
}

pub fn save_workspace_in(
    dir: &Path,
    url: &str,
    mut entry: WorkspaceEntry,
) -> Result<PathBuf, ConfigError> {
    entry.remotes = normalize_remotes(entry.remotes);
    mutate_workspaces_in(dir, url, |workspaces, normalized| {
        workspaces.insert(normalized, entry);
        true
    })
}

pub fn update_workspace_remotes(url: &str, remotes: Vec<String>) -> Result<(), ConfigError> {
    let dir = config_dir()?;
    update_workspace_remotes_in(&dir, url, remotes)
}

pub fn update_workspace_remotes_in(
    dir: &Path,
    url: &str,
    remotes: Vec<String>,
) -> Result<(), ConfigError> {
    mutate_workspaces_in(dir, url, |workspaces, normalized| {
        let Some(entry) = workspaces.get_mut(&normalized) else {
            return false;
        };
        entry.remotes = normalize_remotes(remotes);
        true
    })
    .map(|_| ())
}

pub fn resolve_workspace(
    canonical_remote: Option<&str>,
) -> Result<Option<RemoteWorkspace>, ConfigError> {
    let text = |name| non_empty_env(name).and_then(|value| value.into_string().ok());
    let explicit = text(WORKSPACE_ENV);
    if let Some(workspace) = workspace_with_token(explicit.as_deref(), text(TOKEN_ENV).as_deref())?
    {
        return Ok(Some(workspace));
    }
    if explicit.is_none() && canonical_remote.is_none() {
        return Ok(None);
    }
    let dir = match config_dir() {
        Ok(dir) => dir,
        Err(ConfigError::NoConfigDir) if explicit.is_none() => return Ok(None),
        Err(err) => return Err(err),
    };
    resolve_workspace_in(&dir, explicit.as_deref(), canonical_remote)
}

fn workspace_with_token(
    workspace: Option<&str>,
    token: Option<&str>,
) -> Result<Option<RemoteWorkspace>, ConfigError> {
    let given = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let (Some(workspace), Some(token)) = (given(workspace), given(token)) else {
        return Ok(None);
    };
    Ok(Some(RemoteWorkspace {
        url: normalize_workspace_url(&workspace)?,
        token,
    }))
}

pub fn resolve_workspace_in(
    dir: &Path,
    explicit_workspace: Option<&str>,
    canonical_remote: Option<&str>,
) -> Result<Option<RemoteWorkspace>, ConfigError> {
    if let Some(raw) = explicit_workspace.map(str::trim).filter(|s| !s.is_empty()) {
        let url = normalize_workspace_url(raw)?;
        let stored = load_workspaces_in(dir)?;
        let Some(entry) = stored.workspaces.get(&url).filter(|e| !e.token.is_empty()) else {
            return Err(ConfigError::MissingCredentials { url });
        };
        return Ok(Some(RemoteWorkspace {
            url,
            token: entry.token.clone(),
        }));
    }
    let Some(raw_remote) = canonical_remote else {
        return Ok(None);
    };
    let wanted = normalize_remote(raw_remote).unwrap_or_else(|| raw_remote.to_owned());
    let stored = match load_workspaces_in(dir) {
        Ok(stored) => stored,
        Err(ConfigError::Io { path, error })
            if path == dir && error.kind() == ErrorKind::PermissionDenied =>
        {
            return Ok(None);
        }
        Err(err) => return Err(err),
    };
    let mut matches: Vec<RemoteWorkspace> = Vec::new();
    for (url, entry) in stored.workspaces {
        if entry.token.is_empty() {
            continue;
        }
        if entry
            .remotes
            .iter()
            .any(|r| normalize_remote(r).as_deref().unwrap_or(r.as_str()) == wanted)
        {
            matches.push(RemoteWorkspace {
                url,
                token: entry.token,
            });
        }
    }
    match matches.len() {
        0 => Ok(None),
        1 => Ok(matches.pop()),
        _ => {
            let workspaces = matches.into_iter().map(|m| m.url).collect();
            Err(ConfigError::AmbiguousRemote {
                remote: wanted,
                workspaces,
            })
        }
    }
}

fn normalize_remotes(remotes: Vec<String>) -> Vec<String> {
    let set: BTreeSet<String> = remotes
        .into_iter()
        .filter_map(|raw| normalize_remote(&raw))
        .collect();
    set.into_iter().collect()
}

fn valid_machine_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_MACHINE_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn generate_machine_id() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    Some(format!("mach_{}", hex_lower(&bytes)))
}

fn check_private_unix(
    path: &Path,
    meta: &std::fs::Metadata,
    what: &str,
) -> Result<(), ConfigError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let uid = rustix::process::getuid().as_raw();
        if meta.uid() != uid {
            return Err(ConfigError::UnsafePath {
                path: path.to_path_buf(),
                reason: format!("{what} is owned by another user"),
            });
        }
        if (meta.permissions().mode() & 0o077) != 0 {
            return Err(ConfigError::UnsafePath {
                path: path.to_path_buf(),
                reason: format!("{what} permissions are too permissive; expected private mode"),
            });
        }
    }
    #[cfg(not(unix))]
    let _ = (path, meta, what);
    Ok(())
}

fn existing_private_dir(dir: &Path) -> Result<bool, ConfigError> {
    match std::fs::symlink_metadata(dir) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(ConfigError::Io {
            path: dir.to_path_buf(),
            error,
        }),
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(ConfigError::UnsafePath {
                    path: dir.to_path_buf(),
                    reason: "expected a private directory, not a symlink".into(),
                });
            }
            check_private_unix(dir, &meta, "directory")?;
            Ok(true)
        }
    }
}

pub fn ensure_private_dir(dir: &Path) -> Result<(), ConfigError> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent).map_err(|error| ConfigError::Io {
            path: parent.to_path_buf(),
            error,
        })?;
    }
    match std::fs::symlink_metadata(dir) {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            if let Err(error) = builder.create(dir)
                && error.kind() != ErrorKind::AlreadyExists
            {
                return Err(ConfigError::Io {
                    path: dir.to_path_buf(),
                    error,
                });
            }
        }
        Err(error) => {
            return Err(ConfigError::Io {
                path: dir.to_path_buf(),
                error,
            });
        }
        Ok(_) => {}
    }
    let meta = std::fs::symlink_metadata(dir).map_err(|error| ConfigError::Io {
        path: dir.to_path_buf(),
        error,
    })?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(ConfigError::UnsafePath {
            path: dir.to_path_buf(),
            reason: "expected a real directory, not a symlink".into(),
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let uid = rustix::process::getuid().as_raw();
        if meta.uid() != uid {
            return Err(ConfigError::UnsafePath {
                path: dir.to_path_buf(),
                reason: "owned by another user".into(),
            });
        }
        if (meta.permissions().mode() & 0o777) != 0o700 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(
                |error| ConfigError::Io {
                    path: dir.to_path_buf(),
                    error,
                },
            )?;
        }
    }
    Ok(())
}

fn ensure_regular_if_present(path: &Path) -> Result<(), ConfigError> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(ConfigError::Io {
            path: path.to_path_buf(),
            error,
        }),
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
            Err(ConfigError::UnsafePath {
                path: path.to_path_buf(),
                reason: "expected a regular file, not a symlink".into(),
            })
        }
        Ok(_) => Ok(()),
    }
}

fn read_regular_file(path: &Path) -> Result<Option<String>, ConfigError> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(ConfigError::Io {
                path: path.to_path_buf(),
                error,
            });
        }
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(ConfigError::UnsafePath {
                    path: path.to_path_buf(),
                    reason: "expected a regular file, not a symlink or special file".into(),
                });
            }
        }
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc_nofollow());
    match options.open(path) {
        Ok(mut file) => {
            let meta = file.metadata().map_err(|error| ConfigError::Io {
                path: path.to_path_buf(),
                error,
            })?;
            if !meta.is_file() {
                return Err(ConfigError::UnsafePath {
                    path: path.to_path_buf(),
                    reason: "expected a regular file".into(),
                });
            }
            check_private_unix(path, &meta, "file")?;
            let mut text = String::new();
            file.read_to_string(&mut text)
                .map_err(|error| ConfigError::Io {
                    path: path.to_path_buf(),
                    error,
                })?;
            Ok(Some(text))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => {
            if is_symlink_open_error(&error) {
                return Err(ConfigError::UnsafePath {
                    path: path.to_path_buf(),
                    reason: "symlinks are refused".into(),
                });
            }
            Err(ConfigError::Io {
                path: path.to_path_buf(),
                error,
            })
        }
    }
}

#[cfg(unix)]
fn libc_nofollow() -> i32 {
    rustix::fs::OFlags::NOFOLLOW.bits() as i32
}

#[cfg(unix)]
fn is_symlink_open_error(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error())
}

#[cfg(not(unix))]
fn is_symlink_open_error(_error: &std::io::Error) -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    #[test]
    fn machine_id_is_created_0600_inside_0700_dir_and_remains_stable() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("quadratique");

        assert_eq!(read_machine_id_in(&dir), None);
        assert!(!dir.exists(), "read_machine_id must not create dir");

        let first = ensure_machine_id_in(&dir).expect("first machine id");
        let second = ensure_machine_id_in(&dir).expect("stable machine id");
        assert_eq!(first, second);
        assert!(first.starts_with("mach_"));

        let dir_mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        let file_mode = std::fs::metadata(dir.join(MACHINE_ID_FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);
    }

    #[test]
    fn save_workspace_permissions_remote_resolution_and_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("quadratique");

        let saved_path = save_workspace_in(
            &dir,
            "https://Team.Example.com:443/",
            WorkspaceEntry {
                token: "qdt_alpha".into(),
                token_label: Some("cli".into()),
                user: Some("alice".into()),
                remotes: vec!["git@GitHub.com:Org/Repo.git".into()],
            },
        )
        .expect("save workspace");

        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&saved_path).unwrap().permissions().mode() & 0o777,
            0o600
        );

        let resolved = resolve_workspace_in(&dir, None, Some("https://github.com/Org/Repo"))
            .unwrap()
            .expect("matched");
        assert_eq!(resolved.url, "https://team.example.com");
        assert_eq!(resolved.token, "qdt_alpha");

        save_workspace_in(
            &dir,
            "http://127.0.0.1:8080/",
            WorkspaceEntry {
                token: "qdt_beta".into(),
                token_label: None,
                user: None,
                remotes: vec!["https://github.com/Org/Repo".into()],
            },
        )
        .expect("save second workspace");

        let ambiguous = resolve_workspace_in(&dir, None, Some("https://github.com/Org/Repo"))
            .expect_err("ambiguous remote must fail closed");
        assert!(matches!(ambiguous, ConfigError::AmbiguousRemote { .. }));

        let explicit = resolve_workspace_in(
            &dir,
            Some("http://127.0.0.1:8080"),
            Some("https://github.com/Org/Repo"),
        )
        .unwrap()
        .expect("explicit workspace wins");
        assert_eq!(explicit.token, "qdt_beta");

        let sym_dir = tmp.path().join("symdir");
        symlink(&dir, &sym_dir).unwrap();
        assert!(matches!(
            load_workspaces_in(&sym_dir),
            Err(ConfigError::UnsafePath { .. })
        ));

        let real_dir = tmp.path().join("realdir");
        ensure_private_dir(&real_dir).unwrap();
        symlink(tmp.path().join("elsewhere"), real_dir.join(WORKSPACES_FILE)).unwrap();
        assert!(matches!(
            load_workspaces_in(&real_dir),
            Err(ConfigError::UnsafePath { .. })
        ));
    }

    #[test]
    fn a_workspace_and_a_token_from_the_environment_need_no_saved_entry() {
        assert_eq!(
            workspace_with_token(Some("https://Team.Example.com:443/"), Some("qdt_ci\n")).unwrap(),
            Some(RemoteWorkspace {
                url: "https://team.example.com".into(),
                token: "qdt_ci".into(),
            })
        );
        for (workspace, token) in [
            (None, Some("qdt_ci")),
            (Some(" "), Some("qdt_ci")),
            (Some("https://team.example.com"), None),
            (Some("https://team.example.com"), Some(" ")),
        ] {
            assert_eq!(workspace_with_token(workspace, token).unwrap(), None);
        }
        let refused = workspace_with_token(Some("http://team.example.com"), Some("qdt_ci"))
            .expect_err("a token never goes to an insecure workspace");
        assert!(!refused.to_string().contains("qdt_ci"), "{refused}");
    }

    #[test]
    fn normalizes_urls_and_rejects_insecure_non_loopback() {
        assert_eq!(
            normalize_workspace_url("https://Quadratique.Example.com:443/").unwrap(),
            "https://quadratique.example.com"
        );
        assert_eq!(
            normalize_workspace_url("http://127.0.0.1:4123/").unwrap(),
            "http://127.0.0.1:4123"
        );
        assert!(normalize_workspace_url("http://example.com").is_err());
        assert!(normalize_workspace_url("https://user@example.com").is_err());
        assert!(normalize_workspace_url("https://example.com?foo=bar").is_err());
    }

    #[test]
    fn enforces_private_modes_rejects_empty_and_fifo_and_repairs_zero_byte_machine_id() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("quadratique");
        let saved_path = save_workspace_in(
            &dir,
            "https://team.example.com",
            WorkspaceEntry {
                token: "qdt_alpha".into(),
                token_label: None,
                user: None,
                remotes: vec!["https://github.com/Org/Repo".into()],
            },
        )
        .unwrap();

        std::fs::set_permissions(&saved_path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let denied = resolve_workspace_in(&dir, None, Some("https://github.com/Org/Repo"))
            .expect_err("unreadable workspaces.json must fail closed");
        assert!(matches!(denied, ConfigError::Io { .. }));

        std::fs::set_permissions(&saved_path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let loose_file = resolve_workspace_in(&dir, None, Some("https://github.com/Org/Repo"))
            .expect_err("0644 workspaces.json must be refused");
        assert!(matches!(loose_file, ConfigError::UnsafePath { .. }));

        std::fs::set_permissions(&saved_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let loose_dir = resolve_workspace_in(&dir, None, Some("https://github.com/Org/Repo"))
            .expect_err("0755 config dir must be refused on read");
        assert!(matches!(loose_dir, ConfigError::UnsafePath { .. }));

        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(&saved_path, "").unwrap();
        assert!(matches!(
            resolve_workspace_in(&dir, None, Some("https://github.com/Org/Repo")),
            Err(ConfigError::Malformed { .. })
        ));

        std::fs::remove_file(&saved_path).unwrap();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&saved_path)
                .status()
                .expect("mkfifo")
                .success()
        );
        assert!(matches!(
            load_workspaces_in(&dir),
            Err(ConfigError::UnsafePath { .. })
        ));
        std::fs::remove_file(&saved_path).unwrap();

        let machine_path = dir.join(MACHINE_ID_FILE);
        create_private(&machine_path).unwrap();
        let repaired = ensure_machine_id_in(&dir).expect("zero-byte machine-id repaired");
        assert!(repaired.starts_with("mach_"));
        assert_eq!(
            ensure_machine_id_in(&dir).as_deref(),
            Some(repaired.as_str())
        );
        assert_eq!(
            std::fs::metadata(&machine_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );

        let blocked_home = tmp.path().join("blocked-home");
        std::fs::create_dir_all(&blocked_home).unwrap();
        std::fs::set_permissions(&blocked_home, std::fs::Permissions::from_mode(0o000)).unwrap();
        let sandbox_res = resolve_workspace_in(
            &blocked_home.join("quadratique"),
            None,
            Some("https://github.com/Org/Repo"),
        );
        std::fs::set_permissions(&blocked_home, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(sandbox_res.unwrap(), None);
    }
}
