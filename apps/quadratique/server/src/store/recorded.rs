use std::path::{Path, PathBuf};

use super::backend::{Cells, SqlBackend};
use super::engine::{RusqliteBackend, check_not_doltlite, refuse_git_work_tree};
use super::error::StoreError;
use super::migrate::{MIGRATIONS, schema_version};

pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

pub struct Recorded {
    pub schema: i64,
    pub repositories: Vec<PathBuf>,
}

pub fn read_recorded(path: &Path) -> Result<Option<Recorded>, StoreError> {
    if let Some(folder) = path.parent() {
        refuse_git_work_tree(folder)?;
    }
    check_not_doltlite(path)?;
    if !path.is_file() {
        return Ok(None);
    }
    let backend = RusqliteBackend::open_reader(path)?;
    let schema = schema_version(&backend)?;
    let repositories = if schema <= SCHEMA_VERSION {
        backend
            .query(
                "SELECT repository FROM projects WHERE repository IS NOT NULL ORDER BY key",
                &[],
            )?
            .iter()
            .filter_map(|row| Cells(row).opt_text(0).map(PathBuf::from))
            .collect()
    } else {
        Vec::new()
    };
    Ok(Some(Recorded {
        schema,
        repositories,
    }))
}
