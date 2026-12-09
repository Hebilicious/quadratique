use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use acid_cat_core::{CallFailure, Kind};
use quadratique_server::catalog::{WorkspaceExportInput, WorkspaceImportInput};
use quadratique_server::server::Paths;
use quadratique_server::store::{StoreError, export_store, import_store, verify_store};
use serde_json::{Value, json};

use crate::commands::{self, refused};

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

pub async fn export(input: WorkspaceExportInput) -> Result<(), CallFailure> {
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
            let mut writer = LazyFileWriter::new(dest.clone());
            let result = export_store(&paths.database, &mut writer);
            if result.is_err() {
                let created = writer.writer.take().is_some();
                if created {
                    let _ = std::fs::remove_file(&dest);
                }
            }
            let report = result.map_err(map_store_error)?;
            writer
                .flush()
                .map_err(|error| refused(Kind::Internal, error.to_string()))?;
            let summary = json!({
                "path": dest,
                "schemaVersion": report.schema_version,
                "eventCount": report.event_count,
                "projectCount": report.project_count,
                "issueCount": report.issue_count,
                "headCommitId": report.head_commit_id,
            });
            println!(
                "{}",
                serde_json::to_string(&summary)
                    .map_err(|error| refused(Kind::Internal, error.to_string()))?
            );
        }
        Ok(())
    })
    .await
    .map_err(|error| refused(Kind::Internal, error.to_string()))?
}

pub async fn import(input: WorkspaceImportInput) -> Result<Value, CallFailure> {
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
