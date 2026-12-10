use std::io::{self, BufWriter};
use std::path::PathBuf;
use std::process::ExitCode;

use quadratique_migrate_doltlite::export::{export_path, export_to_writer};

const USAGE: &str = "Usage: quadratique-migrate-doltlite <input.db> <output.jsonl | ->";

fn main() -> ExitCode {
    match run() {
        Ok(Some(code)) => code,
        Ok(None) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("quadratique-migrate-doltlite: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<Option<ExitCode>, Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let Some(first) = args.next() else {
        eprintln!("{USAGE}");
        return Ok(Some(ExitCode::from(2)));
    };
    if first == "-h" || first == "--help" {
        println!("{USAGE}");
        return Ok(None);
    }
    if first == "-V" || first == "--version" {
        println!("quadratique-migrate-doltlite {}", env!("CARGO_PKG_VERSION"));
        return Ok(None);
    }
    let Some(second) = args.next() else {
        eprintln!("{USAGE}");
        return Ok(Some(ExitCode::from(2)));
    };
    if args.next().is_some() {
        eprintln!("{USAGE}");
        return Ok(Some(ExitCode::from(2)));
    }

    let input = PathBuf::from(&first);
    let report = if second == "-" {
        let stdout = io::stdout().lock();
        export_to_writer(&input, BufWriter::new(stdout))?
    } else {
        export_path(&input, &PathBuf::from(&second))?
    };

    eprintln!(
        "Exported {} events, {} projects, {} issues (source schema v{} -> v{})",
        report.event_count,
        report.project_count,
        report.issue_count,
        report.source_schema_version,
        quadratique_migrate_doltlite::TARGET_SCHEMA_VERSION,
    );
    Ok(None)
}
