//! glyph-recover — rebuild missing notes from backups, meetings/ exports,
//! orphaned rows and stray recordings. See `store/recovery.rs`.
//!
//!   cargo run --bin glyph-recover -- [--data-dir DIR]            # preview only
//!   cargo run --bin glyph-recover -- [--data-dir DIR] --apply    # write
//!
//! `--apply` first writes `backups/pre-recovery-<unix>.db` and refuses to run
//! while Glyph is open (pass `--force` to override).

#[allow(dead_code)]
#[path = "../store/recovery.rs"]
mod recovery;

use std::path::PathBuf;
use std::process::ExitCode;

fn default_data_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/ai.oltaflock.glyph"))
}

fn glyph_running() -> bool {
    std::process::Command::new("pgrep")
        .args(["-f", "Glyph.app/Contents/MacOS"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut data_dir = default_data_dir();
    let mut apply = false;
    let mut force = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--apply" => apply = true,
            "--force" => force = true,
            "--data-dir" => data_dir = args.next().map(PathBuf::from),
            other => {
                eprintln!("unknown argument: {other}");
                return ExitCode::from(2);
            }
        }
    }
    let Some(dir) = data_dir else {
        eprintln!("no data dir (set --data-dir)");
        return ExitCode::from(2);
    };
    let db = dir.join("glyph.db");
    if !db.is_file() {
        eprintln!("{} not found", db.display());
        return ExitCode::from(2);
    }
    if apply && !force && glyph_running() {
        eprintln!("Glyph is running. Quit it first (or pass --force).");
        return ExitCode::from(3);
    }
    match run(&dir, &db, apply) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("recovery failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(dir: &std::path::Path, db: &std::path::Path, apply: bool) -> Result<(), recovery::RecoveryError> {
    let mut conn = rusqlite::Connection::open(db)?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    if apply {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let snap = dir.join("backups").join(format!("pre-recovery-{stamp}.db"));
        std::fs::create_dir_all(dir.join("backups"))?;
        conn.execute("VACUUM INTO ?1", [snap.to_string_lossy().to_string()])?;
        println!("safety snapshot: {}", snap.display());
        ensure_soft_delete(&mut conn)?;
    }
    let report = recovery::recover(&mut conn, dir, apply)?;
    println!("{}", if apply { "APPLIED" } else { "DRY RUN (nothing written; add --apply)" });
    print!("{report}");
    Ok(())
}

/// Same as the app's migration 0002 (idempotent), so a DB written by an older
/// Glyph build can hold trashed duplicates. The app skips 0002 if the column
/// is already there.
fn ensure_soft_delete(conn: &mut rusqlite::Connection) -> Result<(), recovery::RecoveryError> {
    let has: bool = conn
        .prepare("SELECT 1 FROM pragma_table_info('notes') WHERE name = 'deleted_at'")?
        .exists([])?;
    if has {
        return Ok(());
    }
    let tx = conn.transaction()?;
    tx.execute_batch(include_str!("../../migrations/0002_soft_delete.sql"))?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL);
         INSERT INTO schema_version (version) SELECT 2 WHERE NOT EXISTS (SELECT 1 FROM schema_version WHERE version >= 2);",
    )?;
    tx.commit()?;
    println!("added notes.deleted_at (migration 0002)");
    Ok(())
}
