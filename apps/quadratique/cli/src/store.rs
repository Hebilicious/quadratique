use std::fs::File;
use std::io::{BufReader, BufWriter, Cursor, Read, Write};
use std::path::{Path, PathBuf};

use acid_cat_core::{CallFailure, Kind};
use http::StatusCode;
use quadratique_server::catalog::{WorkspaceExportInput, WorkspaceImportInput};
use quadratique_server::domain::Binding;
use quadratique_server::hosted_auth::{HttpLimits, NativeHttpClient};
use quadratique_server::server::Paths;
use quadratique_server::store::{
    ExportReport, MAX_IMPORT_COMPRESSED_BYTES, MAX_IMPORT_UNCOMPRESSED_BYTES, StoreError,
    export_store, export_summary_from_jsonl, gunzip_limited, gzip_bytes, import_store,
    is_gzip_bytes, verify_store,
};
use serde_json::{Value, json};

use crate::caller;
use crate::commands::{self, refused};
use crate::config::{self, RemoteWorkspace};

const REMOTE_EXPORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
const REMOTE_IMPORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);
const REMOTE_VERIFY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);
const REMOTE_EXPORT_MAX_BYTES: usize = 128 * 1024 * 1024;
const REMOTE_JSON_MAX_BYTES: usize = 1024 * 1024;

fn map_store_error(error: StoreError) -> CallFailure {
    let kind = match &error {
        StoreError::Bundle(_)
        | StoreError::StoreExists(_)
        | StoreError::InsideGitWorkTree(_)
        | StoreError::UnknownCommit(_) => Kind::InvalidInput,
        StoreError::UnmigratedDoltlite { .. }
        | StoreError::Damaged { .. }
        | StoreError::NewerStore { .. } => Kind::Unavailable,
        StoreError::Io(io_error) if io_error.kind() == std::io::ErrorKind::NotFound => {
            Kind::InvalidInput
        }
        _ => Kind::Internal,
    };
    refused(kind, error.to_string())
}

struct LazyFileWriter {
    path: PathBuf,
    writer: Option<BufWriter<File>>,
}

impl LazyFileWriter {
    fn new(path: PathBuf) -> Self {
        Self { path, writer: None }
    }

    fn ensure_open(&mut self) -> std::io::Result<&mut BufWriter<File>> {
        if self.writer.is_none() {
            if let Some(parent) = self.path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
            }
            let file = File::create(&self.path)?;
            self.writer = Some(BufWriter::new(file));
        }
        Ok(self.writer.as_mut().expect("writer initialized"))
    }
}

impl Write for LazyFileWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.ensure_open()?.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match &mut self.writer {
            Some(writer) => writer.flush(),
            None => Ok(()),
        }
    }
}

fn same_existing_file(source: &Path, dest: &Path) -> bool {
    let Ok(src_meta) = std::fs::metadata(source) else {
        return false;
    };
    if let Ok(dst_meta) = std::fs::metadata(dest) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if src_meta.dev() == dst_meta.dev() && src_meta.ino() == dst_meta.ino() {
                return true;
            }
        }
        if let (Ok(s), Ok(d)) = (source.canonicalize(), dest.canonicalize()) {
            return s == d;
        }
    }
    false
}

fn remote_workspace() -> Result<Option<RemoteWorkspace>, CallFailure> {
    let caller = caller::detect(Binding::Cli)
        .map_err(|error| refused(Kind::InvalidInput, error.to_string()))?;
    config::resolve_workspace(caller.working_copy.remote.as_deref())
        .map_err(|error| refused(Kind::InvalidInput, error.to_string()))
}

fn status_refusal_kind(status: StatusCode, json_kind: Option<&str>, default_kind: Kind) -> Kind {
    match status.as_u16() {
        400 | 409 => Kind::InvalidInput,
        401 | 403 | 422 => Kind::Unavailable,
        502..=504 if json_kind.is_none() => Kind::Unavailable,
        _ => match json_kind {
            Some("invalid-input") => Kind::InvalidInput,
            Some("unavailable") => Kind::Unavailable,
            _ => default_kind,
        },
    }
}

fn remote_failure(status: StatusCode, bytes: &[u8], default_kind: Kind) -> CallFailure {
    if let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(bytes)
        && let Some(msg) = map.get("message").and_then(Value::as_str)
    {
        let kind = status_refusal_kind(
            status,
            map.get("kind").and_then(Value::as_str),
            default_kind,
        );
        return refused(kind, msg.to_owned());
    }
    let kind = status_refusal_kind(status, None, default_kind);
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim();
    let msg = if trimmed.is_empty() {
        format!("remote workspace answered {status}")
    } else {
        format!("remote workspace answered {status}: {trimmed}")
    };
    refused(kind, msg)
}

fn header_contains_gzip(headers: &[(String, String)]) -> bool {
    headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("content-encoding") && value.to_ascii_lowercase().contains("gzip")
    })
}

fn write_lazy_output<T>(
    dest: &Path,
    write: impl FnOnce(&mut LazyFileWriter) -> Result<T, CallFailure>,
) -> Result<T, CallFailure> {
    let mut writer = LazyFileWriter::new(dest.to_path_buf());
    match write(&mut writer).and_then(|value| {
        writer
            .flush()
            .map(|()| value)
            .map_err(|error| refused(Kind::Internal, error.to_string()))
    }) {
        Ok(value) => Ok(value),
        Err(error) => {
            if writer.writer.take().is_some() {
                let _ = std::fs::remove_file(dest);
            }
            Err(error)
        }
    }
}

fn write_export_summary(
    dest: &Path,
    workspace: Option<&str>,
    report: &ExportReport,
) -> Result<(), CallFailure> {
    let mut map = serde_json::Map::new();
    map.insert("path".into(), json!(dest));
    if let Some(url) = workspace {
        map.insert("workspace".into(), json!(url));
    }
    map.insert("schemaVersion".into(), json!(report.schema_version));
    map.insert("eventCount".into(), json!(report.event_count));
    map.insert("projectCount".into(), json!(report.project_count));
    map.insert("issueCount".into(), json!(report.issue_count));
    map.insert("headCommitId".into(), json!(report.head_commit_id));
    println!(
        "{}",
        serde_json::to_string(&Value::Object(map))
            .map_err(|error| refused(Kind::Internal, error.to_string()))?
    );
    Ok(())
}

fn read_input_bytes(source: Option<&str>) -> Result<Vec<u8>, CallFailure> {
    let mut raw = Vec::new();
    if source.is_none_or(|path| path == "-") {
        std::io::stdin()
            .read_to_end(&mut raw)
            .map_err(|error| refused(Kind::InvalidInput, error.to_string()))?;
    } else {
        let path = Path::new(source.expect("checked non-stdin"));
        let mut file = File::open(path).map_err(|error| {
            refused(
                Kind::InvalidInput,
                format!("cannot open {}: {error}", path.display()),
            )
        })?;
        file.read_to_end(&mut raw)
            .map_err(|error| refused(Kind::InvalidInput, error.to_string()))?;
    }
    Ok(raw)
}

async fn remote_json_request(
    remote: &RemoteWorkspace,
    method: http::Method,
    path: &str,
    body: Option<(&str, Vec<u8>)>,
    headers: &[(&str, &str)],
    timeout: std::time::Duration,
) -> Result<Value, CallFailure> {
    let http = NativeHttpClient::default();
    let url = format!("{}{path}", remote.url);
    let (status, _, bytes) = http
        .send_bytes(
            method,
            &url,
            body,
            Some(&remote.token),
            headers,
            HttpLimits {
                timeout,
                max_bytes: REMOTE_JSON_MAX_BYTES,
            },
        )
        .await
        .map_err(|error| refused(Kind::Unavailable, error))?;
    if !status.is_success() {
        return Err(remote_failure(status, &bytes, Kind::Internal));
    }
    let mut value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| refused(Kind::Internal, format!("invalid remote response: {error}")))?;
    if let Value::Object(ref mut map) = value {
        map.insert("workspace".into(), Value::String(remote.url.clone()));
    }
    Ok(value)
}

async fn remote_export(remote: RemoteWorkspace, output: Option<String>) -> Result<(), CallFailure> {
    let http = NativeHttpClient::default();
    let url = format!("{}/api/store/export", remote.url);
    let (status, headers, bytes) = http
        .send_bytes(
            http::Method::GET,
            &url,
            None,
            Some(&remote.token),
            &[
                ("accept", "application/x-ndjson"),
                ("accept-encoding", "gzip"),
            ],
            HttpLimits {
                timeout: REMOTE_EXPORT_TIMEOUT,
                max_bytes: REMOTE_EXPORT_MAX_BYTES,
            },
        )
        .await
        .map_err(|error| refused(Kind::Unavailable, error))?;
    if !status.is_success() {
        return Err(remote_failure(status, &bytes, Kind::Internal));
    }

    let is_gzip = header_contains_gzip(&headers) || is_gzip_bytes(&bytes);
    let to_stdout = output.as_deref().is_none_or(|path| path == "-");

    tokio::task::spawn_blocking(move || -> Result<(), CallFailure> {
        let raw = if is_gzip {
            gunzip_limited(&bytes, MAX_IMPORT_UNCOMPRESSED_BYTES).map_err(map_store_error)?
        } else {
            bytes
        };

        if to_stdout {
            let stdout = std::io::stdout();
            let mut writer = BufWriter::new(stdout.lock());
            writer
                .write_all(&raw)
                .and_then(|()| writer.flush())
                .map_err(|error| refused(Kind::Internal, error.to_string()))?;
            return Ok(());
        }

        let dest = PathBuf::from(output.expect("checked non-stdout"));
        let report = export_summary_from_jsonl(BufReader::new(Cursor::new(&raw)))
            .map_err(map_store_error)?;
        write_lazy_output(&dest, |writer| {
            writer
                .write_all(&raw)
                .map_err(|error| refused(Kind::Internal, error.to_string()))
        })?;
        write_export_summary(&dest, Some(&remote.url), &report)
    })
    .await
    .map_err(|error| refused(Kind::Internal, error.to_string()))?
}

async fn remote_import(
    remote: RemoteWorkspace,
    input: WorkspaceImportInput,
) -> Result<Value, CallFailure> {
    let force = input.force.unwrap_or(false);
    let source = input.input;

    let compressed = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, CallFailure> {
        let raw = read_input_bytes(source.as_deref())?;
        let gz = if is_gzip_bytes(&raw) {
            raw
        } else {
            gzip_bytes(&raw).map_err(|error| refused(Kind::Internal, error.to_string()))?
        };
        if gz.len() > MAX_IMPORT_COMPRESSED_BYTES {
            return Err(refused(
                Kind::InvalidInput,
                format!(
                    "compressed bundle ({} bytes) exceeds remote limit ({MAX_IMPORT_COMPRESSED_BYTES} bytes)",
                    gz.len()
                ),
            ));
        }
        Ok(gz)
    })
    .await
    .map_err(|error| refused(Kind::Internal, error.to_string()))??;

    let path = if force {
        "/api/store/import?force=true"
    } else {
        "/api/store/import"
    };
    remote_json_request(
        &remote,
        http::Method::POST,
        path,
        Some(("application/x-ndjson", compressed)),
        &[("content-encoding", "gzip")],
        REMOTE_IMPORT_TIMEOUT,
    )
    .await
}

async fn remote_verify(remote: RemoteWorkspace) -> Result<Value, CallFailure> {
    remote_json_request(
        &remote,
        http::Method::GET,
        "/api/store/verify",
        None,
        &[],
        REMOTE_VERIFY_TIMEOUT,
    )
    .await
}

pub async fn export(input: WorkspaceExportInput) -> Result<(), CallFailure> {
    if let Some(remote) = remote_workspace()? {
        return remote_export(remote, input.output).await;
    }
    let paths = Paths::from_env().map_err(|error| refused(Kind::Internal, error.to_string()))?;
    let output = input.output;
    let to_stdout = output.as_deref().is_none_or(|path| path == "-");

    tokio::task::spawn_blocking(move || -> Result<(), CallFailure> {
        if to_stdout {
            let stdout = std::io::stdout();
            let mut writer = BufWriter::new(stdout.lock());
            export_store(&paths.database, &mut writer).map_err(map_store_error)?;
            writer
                .flush()
                .map_err(|error| refused(Kind::Internal, error.to_string()))?;
        } else {
            let dest = PathBuf::from(output.expect("checked non-stdout"));
            if same_existing_file(&paths.database, &dest) {
                return Err(refused(
                    Kind::InvalidInput,
                    format!(
                        "refusing to overwrite the active store {} with its export",
                        paths.database.display()
                    ),
                ));
            }
            let report = write_lazy_output(&dest, |writer| {
                export_store(&paths.database, writer).map_err(map_store_error)
            })?;
            write_export_summary(&dest, None, &report)?;
        }
        Ok(())
    })
    .await
    .map_err(|error| refused(Kind::Internal, error.to_string()))?
}

pub async fn import(input: WorkspaceImportInput) -> Result<Value, CallFailure> {
    if let Some(remote) = remote_workspace()? {
        return remote_import(remote, input).await;
    }
    let home = commands::home()
        .map_err(|error| refused(commands::home_refusal_kind(&error), error.to_string()))?;
    let _taken = crate::background::reserve_start(&home)
        .await
        .map_err(|error| refused(Kind::Unavailable, error.to_string()))?;
    refuse_if_server_active(&home).await?;

    let target = home.prepared().database();
    let force = input.force.unwrap_or(false);
    let source = input.input;
    let from_stdin = source.as_deref().is_none_or(|path| path == "-");

    let report = tokio::task::spawn_blocking(move || -> Result<_, CallFailure> {
        if from_stdin {
            let stdin = std::io::stdin();
            let reader = BufReader::new(stdin.lock());
            import_store(reader, &target, force).map_err(map_store_error)
        } else {
            let path = Path::new(source.as_deref().expect("checked non-stdin"));
            let file = File::open(path).map_err(|error| {
                refused(
                    Kind::InvalidInput,
                    format!("cannot open {}: {error}", path.display()),
                )
            })?;
            import_store(BufReader::new(file), &target, force).map_err(map_store_error)
        }
    })
    .await
    .map_err(|error| refused(Kind::Internal, error.to_string()))??;

    Ok(json!({
        "path": home.prepared().database(),
        "sourceEngine": report.source_engine,
        "sourceSchemaVersion": report.source_schema_version,
        "schemaVersion": report.schema_version,
        "eventCount": report.event_count,
        "projectCount": report.project_count,
        "issueCount": report.issue_count,
        "headCommitId": report.head_commit_id,
    }))
}

pub async fn verify() -> Result<Value, CallFailure> {
    if let Some(remote) = remote_workspace()? {
        return remote_verify(remote).await;
    }
    let paths = Paths::from_env().map_err(|error| refused(Kind::Internal, error.to_string()))?;
    let database = paths.database;
    let report = tokio::task::spawn_blocking(move || {
        verify_store(&database)
            .map_err(map_store_error)
            .map(|report| (database, report))
    })
    .await
    .map_err(|error| refused(Kind::Internal, error.to_string()))??;

    Ok(json!({
        "path": report.0,
        "schemaVersion": report.1.schema_version,
        "eventCount": report.1.event_count,
        "minSeq": report.1.min_seq,
        "headSeq": report.1.head_seq,
        "fullReplayVerified": report.1.full_replay_verified,
        "snapshotTailVerified": report.1.snapshot_tail_verified,
    }))
}

#[cfg(unix)]
async fn refuse_if_server_active(home: &crate::background::Home) -> Result<(), CallFailure> {
    use crate::background::{Observed, observe, refusal_to_start};

    match observe(home)
        .await
        .map_err(|error| refused(Kind::Unavailable, error.to_string()))?
    {
        Observed::Free => Ok(()),
        Observed::Serving { identity } | Observed::Newer(identity) => Err(refused(
            Kind::Unavailable,
            format!(
                "a server of this home is running (pid {}). Run `quadratique server stop` before importing",
                identity.pid
            ),
        )),
        Observed::OtherDatabase(identity) => Err(refused(
            Kind::Unavailable,
            format!(
                "another server holds this home (pid {}). Stop it before importing",
                identity.pid
            ),
        )),
        other => Err(refused(Kind::Unavailable, refusal_to_start(home, other))),
    }
}

#[cfg(not(unix))]
async fn refuse_if_server_active(_home: &crate::background::Home) -> Result<(), CallFailure> {
    Ok(())
}
