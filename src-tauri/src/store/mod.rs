//! NotesStore (SQLite) — SPEC §11. `open()` applies the schema; the CRUD
//! commands live in `notes_cmds` (M4).
//!
//! Data-safety rules (see `recovery` for the Aug 2026 incident):
//! - foreign keys are enforced on every connection and verified after `open`;
//! - a snapshot is taken *before* any pending migration, and every migration
//!   runs inside a transaction together with its version bump;
//! - deleting a note is a soft delete (`notes.deleted_at`), never a row drop;
//! - backup pruning never removes the snapshot holding the most notes.

pub mod notes_cmds;
pub mod recovery;

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("foreign keys could not be enabled on the notes database")]
    ForeignKeysOff,
}

/// Newest rotating snapshots kept under `<data>/backups/` (plus the
/// high-water snapshot, see `prune_backups`).
const KEEP_BACKUPS: usize = 8;

/// Ordered schema migrations. Each runs once, in its own transaction.
const MIGRATIONS: &[(i64, &str)] = &[
    (1, include_str!("../../migrations/0001_init.sql")),
    (2, include_str!("../../migrations/0002_soft_delete.sql")),
    (3, include_str!("../../migrations/0003_original_text.sql")),
    (4, include_str!("../../migrations/0004_voices.sql")),
];

/// Open (creating if needed) the Glyph database at `db_path` and apply the
/// schema migrations. Returns the live connection.
pub fn open(db_path: &PathBuf) -> Result<Connection, StoreError> {
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut conn = Connection::open(db_path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    enable_foreign_keys(&conn)?;
    if pending_migrations(&conn)? {
        // Snapshot before touching the schema, whatever the note count.
        snapshot(&conn, db_path, "pre-migration");
    }
    apply_migrations(&mut conn)?;
    report_orphans(&conn);
    backup(&conn, db_path);
    Ok(conn)
}

/// Turn on FK enforcement and prove it took (a PRAGMA inside a transaction is
/// silently ignored, so check the value instead of trusting the call).
pub fn enable_foreign_keys(conn: &Connection) -> Result<(), StoreError> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    let on: i64 = conn.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
    if on != 1 {
        return Err(StoreError::ForeignKeysOff);
    }
    Ok(())
}

fn current_version(conn: &Connection) -> Result<i64, StoreError> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL);")?;
    Ok(conn.query_row("SELECT COALESCE(MAX(version), 0) FROM schema_version", [], |r| r.get(0))?)
}

fn pending_migrations(conn: &Connection) -> Result<bool, StoreError> {
    let v = current_version(conn)?;
    // A brand-new file has no notes table yet: nothing to protect.
    let has_notes: bool = conn
        .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='notes'", [], |_| Ok(true))
        .optional()?
        .unwrap_or(false);
    Ok(has_notes && MIGRATIONS.iter().any(|(n, _)| *n > v))
}

fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool, StoreError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let names = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(names.iter().any(|n| n == column))
}

pub(crate) fn apply_migrations(conn: &mut Connection) -> Result<(), StoreError> {
    let current = current_version(conn)?;
    for (version, sql) in MIGRATIONS {
        if *version <= current {
            continue;
        }
        let tx = conn.transaction()?;
        // 0002 / 0003 are ALTER TABLEs; make them idempotent for DBs that
        // already gained the column some other way (e.g. a pre-merge
        // local-first build added original_text by column check).
        let skip = match *version {
            2 => has_column(&tx, "notes", "deleted_at")?,
            3 => has_column(&tx, "segments", "original_text")?,
            _ => false,
        };
        if !skip {
            // `PRAGMA foreign_keys` inside the batch is a no-op in a
            // transaction; enforcement is set on the connection instead.
            tx.execute_batch(sql)?;
        }
        tx.execute("INSERT INTO schema_version (version) VALUES (?1)", [version])?;
        tx.commit()?;
        tracing::info!("applied migration {version:04}");
    }
    // Belt and braces: the column the app reads must exist.
    if !has_column(conn, "notes", "deleted_at")? {
        conn.execute_batch(include_str!("../../migrations/0002_soft_delete.sql"))?;
    }
    if !has_column(conn, "segments", "original_text")? {
        conn.execute_batch(include_str!("../../migrations/0003_original_text.sql"))?;
    }
    Ok(())
}

/// Child rows whose note is gone. Never deleted automatically: they are the
/// raw material `recovery` rebuilds notes from.
fn report_orphans(conn: &Connection) {
    let q = "SELECT (SELECT COUNT(*) FROM segments WHERE note_id NOT IN (SELECT id FROM notes))
                  + (SELECT COUNT(*) FROM generated_notes WHERE note_id NOT IN (SELECT id FROM notes))
                  + (SELECT COUNT(*) FROM action_items WHERE note_id NOT IN (SELECT id FROM notes))";
    match conn.query_row(q, [], |r| r.get::<_, i64>(0)) {
        Ok(0) => {}
        Ok(n) => tracing::warn!("{n} orphaned transcript/notes rows found; run glyph-recover"),
        Err(e) => tracing::warn!("orphan check failed: {e}"),
    }
}

fn row_count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap_or(0)
}

/// `VACUUM INTO <data>/backups/<prefix>-<unix>.db`. Best effort.
fn snapshot(conn: &Connection, db_path: &Path, prefix: &str) -> Option<PathBuf> {
    let parent = db_path.parent()?;
    let dir = parent.join("backups");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!("backup dir: {e}");
        return None;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let target = dir.join(format!("{prefix}-{stamp}.db"));
    if target.exists() {
        return Some(target);
    }
    if let Err(e) = conn.execute("VACUUM INTO ?1", [target.to_string_lossy().to_string()]) {
        tracing::warn!("db backup failed: {e}");
        return None;
    }
    tracing::info!("db backed up → {}", target.display());
    Some(target)
}

/// Rotating snapshot on launch so accidental data loss is always recoverable.
/// Taken whenever there is anything to lose (notes *or* orphaned children).
fn backup(conn: &Connection, db_path: &Path) {
    let anything = ["notes", "segments", "generated_notes", "action_items"]
        .iter()
        .any(|t| row_count(conn, t) > 0);
    if !anything {
        return;
    }
    if snapshot(conn, db_path, "glyph").is_some() {
        if let Some(parent) = db_path.parent() {
            prune_backups(&parent.join("backups"), KEEP_BACKUPS);
        }
    }
}

fn notes_in_snapshot(path: &Path) -> i64 {
    recovery::open_readonly(path)
        .ok()
        .map(|c| row_count(&c, "notes"))
        .unwrap_or(0)
}

/// Keep the newest `keep` `glyph-*.db` snapshots, plus the one holding the
/// most notes. The old rule (newest 8 only) would rotate the last good copy
/// out after eight launches on a damaged DB. `pre-*` snapshots are never pruned.
pub(crate) fn prune_backups(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().starts_with("glyph-"))
                .unwrap_or(false)
        })
        .collect();
    if files.len() <= keep {
        return;
    }
    files.sort();
    let high_water = files
        .iter()
        .max_by_key(|p| (notes_in_snapshot(p), (*p).clone()))
        .cloned();
    let excess = files.len() - keep;
    for f in files.into_iter().take(excess) {
        if Some(&f) == high_water.as_ref() {
            continue;
        }
        if let Err(e) = std::fs::remove_file(&f) {
            tracing::warn!("prune {}: {e}", f.display());
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn temp_dir(tag: &str) -> PathBuf {
        let mut b = [0u8; 6];
        let _ = getrandom::getrandom(&mut b);
        let d = std::env::temp_dir().join(format!(
            "glyph-test-{tag}-{}",
            b.iter().map(|x| format!("{x:02x}")).collect::<String>()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn insert_note(conn: &Connection, id: &str) {
        conn.execute(
            "INSERT INTO notes (id, created_at, updated_at, source) VALUES (?1, 1, 1, 'manual')",
            [id],
        )
        .unwrap();
    }

    #[test]
    fn open_enables_foreign_keys_and_soft_delete_column() {
        let d = temp_dir("open");
        let conn = open(&d.join("glyph.db")).unwrap();
        let fk: i64 = conn.query_row("PRAGMA foreign_keys", [], |r| r.get(0)).unwrap();
        assert_eq!(fk, 1);
        assert!(has_column(&conn, "notes", "deleted_at").unwrap());
        assert!(has_column(&conn, "segments", "original_text").unwrap());
        let v: i64 = conn.query_row("SELECT MAX(version) FROM schema_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 4);
        let voices: i64 = conn.query_row("SELECT COUNT(*) FROM voices", [], |r| r.get(0)).unwrap();
        assert_eq!(voices, 0);
    }

    #[test]
    fn migrating_v1_db_keeps_notes_and_snapshots_first() {
        let d = temp_dir("mig");
        let db = d.join("glyph.db");
        {
            // A v1 database as shipped before this fix.
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL);").unwrap();
            conn.execute_batch(MIGRATIONS[0].1).unwrap();
            conn.execute("INSERT INTO schema_version VALUES (1)", []).unwrap();
            insert_note(&conn, "a");
            conn.execute(
                "INSERT INTO segments (id, note_id, idx, start_ms, end_ms, text) VALUES ('s','a',0,0,1,'hi')",
                [],
            )
            .unwrap();
        }
        let conn = open(&db).unwrap();
        assert_eq!(row_count(&conn, "notes"), 1);
        assert_eq!(row_count(&conn, "segments"), 1);
        let pre: Vec<_> = std::fs::read_dir(d.join("backups"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("pre-migration-"))
            .collect();
        assert_eq!(pre.len(), 1, "pre-migration snapshot must exist");
        drop(conn);
        // Re-open is a no-op migration-wise.
        let conn = open(&db).unwrap();
        assert_eq!(row_count(&conn, "notes"), 1);
    }

    #[test]
    fn hard_delete_cascades_children_so_no_orphans() {
        let d = temp_dir("fk");
        let conn = open(&d.join("glyph.db")).unwrap();
        insert_note(&conn, "a");
        conn.execute(
            "INSERT INTO segments (id, note_id, idx, start_ms, end_ms, text) VALUES ('s','a',0,0,1,'hi')",
            [],
        )
        .unwrap();
        // Orphan inserts are rejected.
        assert!(conn
            .execute(
                "INSERT INTO segments (id, note_id, idx, start_ms, end_ms, text) VALUES ('t','zz',0,0,1,'x')",
                [],
            )
            .is_err());
        conn.execute("DELETE FROM notes WHERE id='a'", []).unwrap();
        assert_eq!(row_count(&conn, "segments"), 0);
    }

    #[test]
    fn prune_keeps_high_water_snapshot() {
        let d = temp_dir("prune");
        let dir = d.join("backups");
        std::fs::create_dir_all(&dir).unwrap();
        // Oldest snapshot has 3 notes, the 9 newer ones are empty.
        for i in 0..10 {
            let c = Connection::open(dir.join(format!("glyph-{:03}.db", i))).unwrap();
            c.execute_batch("CREATE TABLE notes (id TEXT)").unwrap();
            if i == 0 {
                c.execute_batch("INSERT INTO notes VALUES ('a'),('b'),('c')").unwrap();
            }
        }
        prune_backups(&dir, 8);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left.len(), 9);
        assert_eq!(left[0], "glyph-000.db");
        assert!(!left.contains(&"glyph-001.db".to_string()));
    }
}
