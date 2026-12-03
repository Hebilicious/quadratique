//! Spike QUA-124: doltlite compiled to wasm, inside a Worker and a Durable Object.
//!
//! - `GET /mem`: step 2. A store on the in-memory VFS, Quadratique's schema, two dolt commits,
//!   dolt_log and an as-of read with `dolt_at_issues`.
//! - `POST /do/<name>/write`: step 3. One issue written and committed in the store of the
//!   Durable Object `<name>`, whose files live in the object's SQL storage.
//! - `GET /do/<name>/read`: the commits and issues of that store, read back from storage.
//! - `GET /do/<name>/stats`, `POST /do/<name>/reset-stats`: wasm memory, SQLite memory and the
//!   VFS counters (step 4).
//! - `POST /do/<name>/action`: one row in a plain action log in the object's SQLite, to compare.

mod db;
mod ffi;
mod vfs;
mod wasi_stubs;

use serde_json::{json, Value};
use worker::*;

use db::Db;

const SCHEMA: &str = include_str!("../../../apps/quadratique/server/src/store/schema.sql");
const AUTHOR: &str = "spike <spike@quadratique.local>";

fn engine_version() -> String {
    unsafe { std::ffi::CStr::from_ptr(ffi::sqlite3_libversion()) }
        .to_string_lossy()
        .into_owned()
}

fn wasm_memory_bytes() -> f64 {
    use wasm_bindgen::JsCast;
    let memory: js_sys::WebAssembly::Memory = wasm_bindgen::memory().unchecked_into();
    memory.buffer().unchecked_into::<js_sys::ArrayBuffer>().byte_length() as f64
}

fn commit(db: &Db, message: &str) -> std::result::Result<String, String> {
    db.one("SELECT dolt_commit('-Am', ?, '--author', ?)", &[message, AUTHOR])?
        .ok_or_else(|| "dolt_commit returned no hash".to_string())
}

fn insert_project(db: &Db) -> std::result::Result<(), String> {
    db.exec(
        "INSERT OR IGNORE INTO projects (key, name, default_branch, moves) VALUES ('QUA', 'Quadratique', 'main', '{}');
         INSERT OR IGNORE INTO statuses (project, key, name, category, position) VALUES ('QUA', 'todo', 'Todo', 'unstarted', 1);",
    )
}

fn insert_issue(db: &Db, title: &str) -> std::result::Result<String, String> {
    let number = db
        .one("SELECT next_number FROM projects WHERE key = 'QUA'", &[])?
        .ok_or("no project")?;
    let id = format!("QUA-{number}");
    db.query(
        "INSERT INTO issues (id, project, number, title, status, sort_order, created_by, created_at, updated_at)
         VALUES (?, 'QUA', ?, ?, 'todo', ?, '{\"kind\":\"agent\",\"name\":\"spike\"}', datetime('now'), datetime('now'))",
        &[&id, &number, title, &number],
    )?;
    db.exec("UPDATE projects SET next_number = next_number + 1 WHERE key = 'QUA'")?;
    Ok(id)
}

/// Step 2: the whole scenario on the in-memory VFS.
fn memory_scenario() -> std::result::Result<Value, String> {
    let db = Db::open("/mem-store", "mem")?;
    db.exec(SCHEMA)?;
    insert_project(&db)?;
    let id = insert_issue(&db, "first title")?;
    let first = commit(&db, &format!("create {id}"))?;
    db.query("UPDATE issues SET title = 'second title' WHERE id = ?", &[&id])?;
    let second = commit(&db, &format!("retitle {id}"))?;
    let log = db.query("SELECT commit_hash, message FROM dolt_log", &[])?;
    let as_of_first = db.one(&format!("SELECT title FROM dolt_at_issues('{first}') WHERE id = ?"), &[&id])?;
    let now = db.one("SELECT title FROM issues WHERE id = ?", &[&id])?;
    Ok(json!({
        "engine": engine_version(),
        "commits": { "first": first, "second": second },
        "dolt_log": log,
        "title_as_of_first_commit": as_of_first,
        "title_now": now,
        "files": vfs::file_sizes(),
    }))
}

fn open_durable_store() -> std::result::Result<Db, String> {
    let db = Db::open("/store", "do")?;
    let has_schema = db.one("SELECT count(*) FROM sqlite_master WHERE name = 'issues'", &[])?;
    if has_schema.as_deref() == Some("0") {
        db.exec(SCHEMA)?;
        insert_project(&db)?;
        commit(&db, "schema")?;
    }
    Ok(db)
}

fn durable_read(db: &Db) -> std::result::Result<Value, String> {
    Ok(json!({
        "dolt_log": db.query("SELECT commit_hash, message, date FROM dolt_log", &[])?,
        "issues": db.query("SELECT id, title FROM issues ORDER BY number", &[])?,
    }))
}

fn stats() -> Value {
    let (used, high) = unsafe { (ffi::sqlite3_memory_used(), ffi::sqlite3_memory_highwater(0)) };
    vfs::STATS.with(|s| {
        let s = s.borrow();
        json!({
            "wasm_memory_bytes": wasm_memory_bytes(),
            "sqlite_memory_used": used,
            "sqlite_memory_highwater": high,
            "vfs": {
                "reads": s.reads, "writes": s.writes, "bytes_written": s.bytes_written,
                "blocks_written": s.blocks_written, "blocks_loaded": s.blocks_loaded,
                "storage_rows_written": s.storage_rows_written,
            },
            "files": vfs::file_sizes(),
        })
    })
}

fn json_response(result: std::result::Result<Value, String>) -> Result<Response> {
    match result {
        Ok(value) => Response::from_json(&value),
        Err(error) => Ok(Response::from_json(&json!({ "error": error }))?.with_status(500)),
    }
}

#[durable_object]
pub struct ProjectStore {
    state: State,
}

impl DurableObject for ProjectStore {
    fn new(state: State, _env: Env) -> Self {
        Self { state }
    }

    async fn fetch(&self, req: Request) -> Result<Response> {
        vfs::set_storage(self.state.storage().sql());
        let path = req.path();
        let action = path.rsplit('/').next().unwrap_or("");
        let result = match (req.method(), action) {
            (Method::Post, "write") => (|| {
                let db = open_durable_store()?;
                let id = insert_issue(&db, "written in a Durable Object")?;
                let hash = commit(&db, &format!("create {id}"))?;
                Ok(json!({ "issue": id, "commit": hash }))
            })(),
            (Method::Get, "read") => open_durable_store().and_then(|db| durable_read(&db)),
            (Method::Get, "stats") => {
                let mut value = stats();
                value["durable_object_storage_bytes"] = json!(self.state.storage().sql().database_size());
                Ok(value)
            }
            (Method::Post, "reset-stats") => {
                vfs::STATS.with(|s| *s.borrow_mut() = Default::default());
                Ok(json!({ "reset": true }))
            }
            (Method::Post, "action") => {
                // The comparison for step 4: one row in an action log in the object's own SQLite.
                let sql = self.state.storage().sql();
                sql.exec("CREATE TABLE IF NOT EXISTS actions (seq INTEGER PRIMARY KEY, at TEXT NOT NULL, body TEXT NOT NULL)", None)?;
                let cursor = sql.exec(
                    "INSERT INTO actions (at, body) VALUES (datetime('now'), ?)",
                    vec![r#"{"kind":"create","title":"written in a Durable Object"}"#.into()],
                )?;
                let _ = cursor.raw().count();
                Ok(json!({ "rows_written": cursor.rows_written() }))
            }
            (Method::Post, "forget") => {
                // Drops the isolate's copy, so the next read comes from storage alone.
                vfs::forget_persistent_files();
                Ok(json!({ "forgotten": true }))
            }
            _ => return Response::error("not found", 404),
        };
        json_response(result)
    }
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let path = req.path();
    if path == "/mem" {
        return json_response(memory_scenario());
    }
    if let Some(rest) = path.strip_prefix("/do/") {
        let name = rest.split('/').next().unwrap_or("default");
        let stub = env.durable_object("PROJECT_STORE")?.get_by_name(name)?;
        return stub.fetch_with_request(req).await;
    }
    Response::error("routes: /mem, /do/<name>/{write,read,stats,forget}", 404)
}
