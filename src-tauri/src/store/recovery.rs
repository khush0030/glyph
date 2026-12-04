//! One-shot recovery: rebuild missing `notes` rows from every source Glyph
//! leaves on disk, without duplicates.
//!
//! Incident (Aug 2026): the live DB had 0 notes but 29 orphaned segments and 1
//! orphaned generated note; replaying its WAL showed four `delete_note` calls
//! (hard delete + cascade + audio removal) within ~21 s of the 27 Aug 12:25
//! launch, on top of earlier June losses visible only in `meetings/`.
//!
//! Sources, in priority order (an earlier source wins for the same note id):
//! 1. `backups/*.db` snapshots, newest first (full rows: note, transcript,
//!    generated notes, action items);
//! 2. `meetings/<id>/{notes.md,transcript.txt}` exports;
//! 3. orphaned `segments` / `generated_notes` / `action_items` in the live DB;
//! 4. `recordings/rec-<ms>.wav` files no note points at (attached to the
//!    closest audio-less note, else a draft "Recovered recording" note so the
//!    user can re-transcribe it).
//!
//! Dedup: by note id first, then by transcript fingerprint (the same meeting
//! re-saved under a new id). Child tables are only filled for a note that has
//! none of that kind yet, so running recovery twice changes nothing.
//!
//! This file must stay self-contained (no `crate::` paths): the
//! `glyph-recover` binary includes it with `#[path]`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RecoveryError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RecoveryReport {
    pub notes_before: i64,
    pub notes_after: i64,
    pub from_backups: usize,
    pub from_meeting_folders: usize,
    pub from_orphans: usize,
    pub from_recordings: usize,
    pub audio_attached: usize,
    pub duplicates_skipped: usize,
    pub segments_added: usize,
    pub generated_added: usize,
    pub action_items_added: usize,
    pub recovered_titles: Vec<String>,
}

impl std::fmt::Display for RecoveryReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "notes before:          {}", self.notes_before)?;
        writeln!(f, "notes after:           {}", self.notes_after)?;
        writeln!(f, "  from backups:        {}", self.from_backups)?;
        writeln!(f, "  from meetings/:      {}", self.from_meeting_folders)?;
        writeln!(f, "  from orphan rows:    {}", self.from_orphans)?;
        writeln!(f, "  from recordings/:    {}", self.from_recordings)?;
        writeln!(f, "audio files attached:  {}", self.audio_attached)?;
        writeln!(f, "duplicates skipped:    {}", self.duplicates_skipped)?;
        writeln!(f, "segments added:        {}", self.segments_added)?;
        writeln!(f, "generated notes added: {}", self.generated_added)?;
        writeln!(f, "action items added:    {}", self.action_items_added)?;
        for t in &self.recovered_titles {
            writeln!(f, "  + {t}")?;
        }
        Ok(())
    }
}

/// Open a snapshot strictly read-only (`immutable=1`: no -wal/-shm created).
pub fn open_readonly(path: &Path) -> Result<Connection, rusqlite::Error> {
    let uri = format!("file:{}?immutable=1", path.to_string_lossy().replace('?', "%3f").replace('#', "%23"));
    Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

/// Run recovery against `conn` (the live DB) using files under `data_dir`.
/// With `apply = false` everything runs inside a transaction that is rolled
/// back, so the report is an exact preview.
pub fn recover(conn: &mut Connection, data_dir: &Path, apply: bool) -> Result<RecoveryReport, RecoveryError> {
    let mut rep = RecoveryReport::default();
    let tx = conn.transaction()?;
    rep.notes_before = count(&tx, "SELECT COUNT(*) FROM notes")?;

    let mut prints = existing_fingerprints(&tx)?;

    // 1. Backups, newest first.
    for b in list_backups(&data_dir.join("backups"))? {
        match open_readonly(&b) {
            Ok(src) => {
                if let Err(e) = recover_from_backup(&tx, &src, &mut prints, &mut rep) {
                    tracing::warn!("backup {} skipped: {e}", b.display());
                }
            }
            Err(e) => tracing::warn!("backup {} unreadable: {e}", b.display()),
        }
    }

    // 2. meetings/<id>/ exports.
    let mdir = data_dir.join("meetings");
    if mdir.is_dir() {
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(&mdir)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        for d in dirs {
            recover_from_folder(&tx, &d, &mut prints, &mut rep)?;
        }
    }

    // 3. Orphaned child rows.
    recover_orphans(&tx, &mut prints, &mut rep)?;

    // 4. Unreferenced recordings.
    recover_recordings(&tx, &data_dir.join("recordings"), &mut rep)?;

    rep.notes_after = count(&tx, "SELECT COUNT(*) FROM notes")?;
    if apply {
        tx.commit()?;
    } else {
        tx.rollback()?;
    }
    Ok(rep)
}

fn count(conn: &Connection, sql: &str) -> rusqlite::Result<i64> {
    conn.query_row(sql, [], |r| r.get(0))
}

fn note_exists(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row("SELECT 1 FROM notes WHERE id = ?1", [id], |_| Ok(()))
        .optional()?
        .is_some())
}

fn has_column(conn: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let names = stmt.query_map([], |r| r.get::<_, String>(1))?.collect::<Result<Vec<_>, _>>()?;
    Ok(names.iter().any(|n| n == column))
}

fn child_count(conn: &Connection, table: &str, id: &str) -> rusqlite::Result<i64> {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table} WHERE note_id = ?1"), [id], |r| r.get(0))
}

fn list_backups(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    if !dir.is_dir() {
        return Ok(vec![]);
    }
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "db").unwrap_or(false))
        .collect();
    // Newest first by the unix stamp in the name, then mtime.
    v.sort_by_key(|p| {
        let stamp = p
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.rsplit('-').next())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        std::cmp::Reverse(stamp)
    });
    Ok(v)
}

// ---------- fingerprints ----------

type Fp = HashSet<String>;

/// Word set of the first 20 transcript lines; `None` if too little text to be
/// a reliable identity. Words, not raw text, so a proofread re-save of the
/// same meeting (Jun 2026: an orphan vs. its `meetings/` export) still matches.
fn fingerprint<'a>(texts: impl Iterator<Item = &'a str>) -> Option<Fp> {
    let words: Fp = texts
        .take(20)
        .flat_map(str::split_whitespace)
        .map(|w| {
            w.trim_matches(|c: char| c.is_ascii_punctuation() || "\u{964}\u{965}\u{2026}\u{201c}\u{201d}\u{2018}\u{2019}".contains(c))
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect();
    (words.len() >= 8).then_some(words)
}

/// Transcripts seen so far; `contains` is a Jaccard match (>= 0.75).
#[derive(Default)]
struct Prints(Vec<Fp>);

impl Prints {
    fn contains(&self, f: &Fp) -> bool {
        self.0.iter().any(|g| {
            let inter = f.intersection(g).count() as f64;
            let union = f.union(g).count() as f64;
            union > 0.0 && inter / union >= 0.75
        })
    }
    fn insert(&mut self, f: Fp) {
        self.0.push(f);
    }
}

fn segment_texts(conn: &Connection, id: &str) -> rusqlite::Result<Vec<String>> {
    let mut s = conn.prepare("SELECT text FROM segments WHERE note_id = ?1 ORDER BY idx LIMIT 20")?;
    let v = s.query_map([id], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

fn existing_fingerprints(conn: &Connection) -> rusqlite::Result<Prints> {
    let mut ids = conn.prepare("SELECT id FROM notes")?;
    let ids = ids.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    let mut out = Prints::default();
    for id in ids {
        let t = segment_texts(conn, &id)?;
        if let Some(f) = fingerprint(t.iter().map(String::as_str)) {
            out.insert(f);
        }
    }
    Ok(out)
}

// ---------- 1. backups ----------

struct NoteRow {
    id: String,
    title: String,
    created_at: i64,
    updated_at: i64,
    source: String,
    lang_mode: String,
    engine: String,
    duration_sec: i64,
    status: String,
    scratch: String,
    audio_path: Option<String>,
}

fn insert_note(tx: &Transaction, n: &NoteRow) -> rusqlite::Result<usize> {
    tx.execute(
        "INSERT OR IGNORE INTO notes (id, title, created_at, updated_at, source, lang_mode, engine, duration_sec, status, scratch, audio_path)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
        params![
            n.id, n.title, n.created_at, n.updated_at, n.source, n.lang_mode, n.engine,
            n.duration_sec, n.status, n.scratch, n.audio_path
        ],
    )
}

/// Keep an audio path only if the file still exists.
fn live_audio(p: Option<String>) -> Option<String> {
    p.filter(|s| !s.is_empty() && Path::new(s).is_file())
}

fn recover_from_backup(
    tx: &Transaction,
    src: &Connection,
    prints: &mut Prints,
    rep: &mut RecoveryReport,
) -> rusqlite::Result<()> {
    let mut stmt = src.prepare(
        "SELECT id, title, created_at, updated_at, source, lang_mode, engine, duration_sec, status, scratch, audio_path FROM notes",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(NoteRow {
                id: r.get(0)?,
                title: r.get(1)?,
                created_at: r.get(2)?,
                updated_at: r.get(3)?,
                source: r.get(4)?,
                lang_mode: r.get(5)?,
                engine: r.get(6)?,
                duration_sec: r.get(7)?,
                status: r.get(8)?,
                scratch: r.get(9)?,
                audio_path: r.get(10)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    for mut n in rows {
        let is_new = !note_exists(tx, &n.id)?;
        if is_new {
            let texts = segment_texts(src, &n.id)?;
            if let Some(f) = fingerprint(texts.iter().map(String::as_str)) {
                if prints.contains(&f) {
                    rep.duplicates_skipped += 1;
                    continue;
                }
                prints.insert(f);
            }
            n.audio_path = live_audio(n.audio_path.take());
            insert_note(tx, &n)?;
            rep.from_backups += 1;
            rep.recovered_titles.push(format!("{} [backup]", display_title(&n.title)));
        }
        copy_children_from(tx, src, &n.id, rep)?;
    }
    Ok(())
}

fn copy_children_from(tx: &Transaction, src: &Connection, id: &str, rep: &mut RecoveryReport) -> rusqlite::Result<()> {
    if child_count(tx, "segments", id)? == 0 {
        let mut s = src.prepare(
            "SELECT id, idx, start_ms, end_ms, text, lang FROM segments WHERE note_id = ?1 ORDER BY idx",
        )?;
        let segs = s
            .query_map([id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (sid, idx, a, b, text, lang) in segs {
            rep.segments_added += tx.execute(
                "INSERT OR IGNORE INTO segments (id, note_id, idx, start_ms, end_ms, text, lang) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![sid, id, idx, a, b, text, lang],
            )?;
        }
    }
    if child_count(tx, "generated_notes", id)? == 0 {
        let g = src
            .query_row(
                "SELECT markdown, model, generated_at FROM generated_notes WHERE note_id = ?1 ORDER BY generated_at DESC LIMIT 1",
                [id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)),
            )
            .optional()?;
        if let Some((md, model, at)) = g {
            rep.generated_added += tx.execute(
                "INSERT INTO generated_notes (note_id, markdown, model, generated_at) VALUES (?1,?2,?3,?4)",
                params![id, md, model, at],
            )?;
        }
    }
    if child_count(tx, "action_items", id)? == 0 {
        let mut s = src.prepare(
            "SELECT id, text, assignee, due_hint, source FROM action_items WHERE note_id = ?1 ORDER BY rowid",
        )?;
        let items = s
            .query_map([id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (aid, text, who, due, source) in items {
            rep.action_items_added += tx.execute(
                "INSERT OR IGNORE INTO action_items (id, note_id, text, assignee, due_hint, source) VALUES (?1,?2,?3,?4,?5,?6)",
                params![aid, id, text, who, due, source],
            )?;
        }
    }
    Ok(())
}

// ---------- 2. meetings/<id>/ ----------

#[derive(Debug, Default, PartialEq)]
pub struct ParsedNotes {
    pub title: Option<String>,
    pub summary: String,
    pub key_points: Vec<String>,
    pub decisions: Vec<String>,
    pub open_questions: Vec<String>,
    pub action_items: Vec<(String, Option<String>, Option<String>)>,
    pub scratch: String,
    pub model: Option<String>,
}

/// Inverse of `notes_cmds::export_notes_md`.
pub fn parse_notes_md(md: &str) -> ParsedNotes {
    let mut p = ParsedNotes::default();
    let mut section = String::new();
    let mut summary = Vec::new();
    let mut scratch = Vec::new();
    for line in md.lines() {
        if let Some(t) = line.strip_prefix("# ") {
            if p.title.is_none() {
                p.title = Some(t.trim().to_string());
            }
            continue;
        }
        if let Some(h) = line.strip_prefix("## ") {
            section = h.trim().to_lowercase();
            continue;
        }
        if line.trim() == "---" {
            section = "footer".into();
            continue;
        }
        if section == "footer" {
            if let Some(m) = line.trim().strip_prefix("_Generated by ").and_then(|s| s.strip_suffix("._")) {
                p.model = Some(m.to_string());
            }
            continue;
        }
        let item = line.strip_prefix("- ").map(str::trim);
        match section.as_str() {
            "summary" => summary.push(line),
            "your notes" => scratch.push(line),
            "key points" => p.key_points.extend(item.map(String::from)),
            "decisions" => p.decisions.extend(item.map(String::from)),
            "open questions" => p.open_questions.extend(item.map(String::from)),
            "action items" => {
                if let Some(it) = item {
                    p.action_items.push(parse_action_item(it));
                }
            }
            _ => {}
        }
    }
    p.summary = summary.join("\n").trim().to_string();
    p.scratch = scratch.join("\n").trim().to_string();
    p
}

fn parse_action_item(s: &str) -> (String, Option<String>, Option<String>) {
    let mut s = s.trim_start_matches("[ ]").trim_start_matches("[x]").trim().to_string();
    let mut due = None;
    if let Some(i) = s.rfind(" _(due ") {
        if s.ends_with(")_") {
            due = Some(s[i + 7..s.len() - 2].to_string());
            s.truncate(i);
        }
    }
    let mut who = None;
    if let Some(i) = s.rfind(" — **") {
        if s.ends_with("**") {
            who = Some(s[i + " — **".len()..s.len() - 2].to_string());
            s.truncate(i);
        }
    }
    (s.trim().to_string(), who, due)
}

#[derive(Debug, PartialEq)]
pub struct ParsedSegment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub lang: Option<String>,
    pub text: String,
}

fn parse_ts(s: &str) -> Option<i64> {
    let (m, sec) = s.split_once(':')?;
    Some((m.trim().parse::<i64>().ok()? * 60 + sec.trim().parse::<i64>().ok()?) * 1000)
}

fn is_lang_code(s: &str) -> bool {
    let (a, b) = s.split_once('-').unwrap_or((s, ""));
    (2..=3).contains(&a.len())
        && a.chars().all(|c| c.is_ascii_lowercase())
        && (b.is_empty() || (b.len() == 2 && b.chars().all(|c| c.is_ascii_uppercase())))
}

/// Inverse of `notes_cmds::export_transcript`: `[m:ss–m:ss] (lang) text`.
pub fn parse_transcript(txt: &str) -> (Option<String>, Vec<ParsedSegment>) {
    let mut title = None;
    let mut out = Vec::new();
    for (i, line) in txt.lines().enumerate() {
        if i == 0 {
            title = line.strip_suffix(" — transcript").map(|t| t.trim().to_string());
            continue;
        }
        let Some(rest) = line.strip_prefix('[') else { continue };
        let Some((range, text)) = rest.split_once("] ") else { continue };
        let Some((a, b)) = range.split_once('–') else { continue };
        let (Some(a), Some(b)) = (parse_ts(a), parse_ts(b)) else { continue };
        let mut text = text.to_string();
        let mut lang = None;
        if let Some(r) = text.strip_prefix('(') {
            if let Some((code, t)) = r.split_once(") ") {
                if is_lang_code(code) {
                    lang = Some(code.to_string());
                    text = t.to_string();
                }
            }
        }
        out.push(ParsedSegment { start_ms: a, end_ms: b, lang, text });
    }
    (title, out)
}

fn mtime_ms(p: &Path) -> Option<i64> {
    let t = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64)
}

fn display_title(t: &str) -> String {
    if t.trim().is_empty() {
        "Untitled meeting".into()
    } else {
        t.trim().to_string()
    }
}

fn recover_from_folder(
    tx: &Transaction,
    dir: &Path,
    prints: &mut Prints,
    rep: &mut RecoveryReport,
) -> Result<(), RecoveryError> {
    let Some(id) = dir.file_name().map(|s| s.to_string_lossy().into_owned()) else { return Ok(()) };
    let notes_p = dir.join("notes.md");
    let tx_p = dir.join("transcript.txt");
    let notes = std::fs::read_to_string(&notes_p).ok().map(|s| parse_notes_md(&s));
    let (t_title, segs) = std::fs::read_to_string(&tx_p)
        .ok()
        .map(|s| parse_transcript(&s))
        .unwrap_or((None, vec![]));
    if notes.is_none() && segs.is_empty() && t_title.is_none() {
        return Ok(());
    }
    let created = [mtime_ms(&tx_p), mtime_ms(&notes_p)].into_iter().flatten().min().unwrap_or(0);
    let updated = [mtime_ms(&tx_p), mtime_ms(&notes_p)].into_iter().flatten().max().unwrap_or(created);

    if !note_exists(tx, &id)? {
        if let Some(f) = fingerprint(segs.iter().map(|s| s.text.as_str())) {
            if prints.contains(&f) {
                rep.duplicates_skipped += 1;
                return Ok(());
            }
            prints.insert(f);
        }
        let title = notes
            .as_ref()
            .and_then(|n| n.title.clone())
            .or(t_title)
            .filter(|t| t != "Untitled meeting")
            .unwrap_or_default();
        let duration = segs.iter().map(|s| s.end_ms).max().unwrap_or(0) / 1000;
        insert_note(
            tx,
            &NoteRow {
                id: id.clone(),
                title: title.clone(),
                created_at: created,
                updated_at: updated,
                source: "recorded".into(),
                lang_mode: "multi".into(),
                engine: "cloud".into(),
                duration_sec: duration,
                status: if notes.is_some() { "ready".into() } else { "draft".into() },
                scratch: notes.as_ref().map(|n| n.scratch.clone()).unwrap_or_default(),
                audio_path: None,
            },
        )?;
        rep.from_meeting_folders += 1;
        rep.recovered_titles.push(format!("{} [meetings/]", display_title(&title)));
    }

    if !segs.is_empty() && child_count(tx, "segments", &id)? == 0 {
        for (i, s) in segs.iter().enumerate() {
            rep.segments_added += tx.execute(
                "INSERT OR IGNORE INTO segments (id, note_id, idx, start_ms, end_ms, text, lang) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![format!("rcv-{id}-{i}"), id, i as i64, s.start_ms, s.end_ms, s.text, s.lang],
            )?;
        }
    }
    if let Some(n) = notes {
        if child_count(tx, "generated_notes", &id)? == 0 {
            let model = n.model.clone().unwrap_or_else(|| "recovered".into());
            let json = serde_json::json!({
                "summary": n.summary, "keyPoints": n.key_points, "decisions": n.decisions,
                "openQuestions": n.open_questions, "model": model
            })
            .to_string();
            rep.generated_added += tx.execute(
                "INSERT INTO generated_notes (note_id, markdown, model, generated_at) VALUES (?1,?2,?3,?4)",
                params![id, json, model, mtime_ms(&notes_p).unwrap_or(updated)],
            )?;
        }
        if child_count(tx, "action_items", &id)? == 0 {
            for (i, (text, who, due)) in n.action_items.iter().enumerate() {
                rep.action_items_added += tx.execute(
                    "INSERT OR IGNORE INTO action_items (id, note_id, text, assignee, due_hint, source) VALUES (?1,?2,?3,?4,?5,'ai')",
                    params![format!("rcv-{id}-a{i}"), id, text, who, due],
                )?;
            }
        }
    }
    Ok(())
}

// ---------- 3. orphans ----------

fn recover_orphans(tx: &Transaction, prints: &mut Prints, rep: &mut RecoveryReport) -> rusqlite::Result<()> {
    let mut s = tx.prepare(
        "SELECT note_id FROM segments WHERE note_id NOT IN (SELECT id FROM notes)
         UNION SELECT note_id FROM generated_notes WHERE note_id NOT IN (SELECT id FROM notes)
         UNION SELECT note_id FROM action_items WHERE note_id NOT IN (SELECT id FROM notes)",
    )?;
    let ids = s.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    drop(s);
    let can_trash = has_column(tx, "notes", "deleted_at")?;
    for id in ids {
        let texts = segment_texts(tx, &id)?;
        let mut duplicate = false;
        if let Some(f) = fingerprint(texts.iter().map(String::as_str)) {
            duplicate = prints.contains(&f);
            if !duplicate {
                prints.insert(f);
            }
        }
        if duplicate {
            rep.duplicates_skipped += 1;
            // Same meeting already present under another id. Keep the rows
            // (recovery never deletes) but parent them to a note that starts
            // in the trash, so they are reachable and FK-consistent. On a
            // pre-soft-delete schema they are left as they are.
            if !can_trash {
                continue;
            }
        }
        let gen_at: Option<i64> = tx
            .query_row("SELECT MIN(generated_at) FROM generated_notes WHERE note_id = ?1", [&id], |r| r.get(0))
            .optional()?
            .flatten();
        let has_gen = gen_at.is_some();
        let created = gen_at.unwrap_or_else(now_ms);
        let duration: i64 = tx
            .query_row("SELECT COALESCE(MAX(end_ms), 0) FROM segments WHERE note_id = ?1", [&id], |r| r.get::<_, i64>(0))?
            / 1000;
        let title = if duplicate {
            format!("Duplicate copy ({})", fmt_date(created))
        } else {
            format!("Recovered meeting ({})", fmt_date(created))
        };
        tx.execute(
            "INSERT OR IGNORE INTO notes (id, title, created_at, updated_at, source, status, duration_sec) VALUES (?1,?2,?3,?3,'recorded',?4,?5)",
            params![id, title, created, if has_gen { "ready" } else { "draft" }, duration],
        )?;
        if duplicate {
            tx.execute("UPDATE notes SET deleted_at = ?2 WHERE id = ?1", params![id, now_ms()])?;
            continue;
        }
        rep.from_orphans += 1;
        rep.recovered_titles.push(format!("{title} [orphan rows]"));
    }
    Ok(())
}

// ---------- 4. recordings ----------

fn wav_duration_secs(path: &Path) -> Option<i64> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = [0u8; 44];
    f.read_exact(&mut h).ok()?;
    let byte_rate = u32::from_le_bytes([h[28], h[29], h[30], h[31]]);
    if byte_rate == 0 {
        return None;
    }
    let total = std::fs::metadata(path).ok()?.len();
    Some((total.saturating_sub(44) / u64::from(byte_rate)) as i64)
}

fn recover_recordings(tx: &Transaction, dir: &Path, rep: &mut RecoveryReport) -> Result<(), RecoveryError> {
    if !dir.is_dir() {
        return Ok(());
    }
    // File names any note already points at.
    let mut s = tx.prepare("SELECT audio_path FROM notes WHERE audio_path IS NOT NULL AND audio_path != ''")?;
    let used: HashSet<String> = s
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter_map(|p| Path::new(&p).file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    drop(s);

    let mut wavs: Vec<(PathBuf, i64)> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy().into_owned();
            let ms = name.strip_prefix("rec-")?.strip_suffix(".wav")?.parse::<i64>().ok()?;
            (!used.contains(&name)).then_some((p, ms))
        })
        .collect();
    wavs.sort_by_key(|(_, ms)| *ms);

    // Audio-less notes, by created_at, as attachment candidates.
    let mut s = tx.prepare("SELECT id, created_at FROM notes WHERE audio_path IS NULL OR audio_path = ''")?;
    let mut free: HashMap<String, i64> = s
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<Result<_, _>>()?;
    drop(s);

    for (path, start) in wavs {
        let duration = wav_duration_secs(&path).unwrap_or(0);
        // Recording end: start + audio length (file mtime as a fallback).
        let end = if duration > 0 { start + duration * 1000 } else { mtime_ms(&path).unwrap_or(start).max(start) };
        let path_s = path.to_string_lossy().into_owned();
        // A note created when this recording started, or exported shortly
        // after it stopped, is the same meeting.
        let best = free
            .iter()
            .filter(|(_, c)| **c >= start - 120_000 && **c <= end + 15 * 60_000)
            .min_by_key(|(_, c)| (**c - start).abs().min((**c - end).abs()))
            .map(|(id, _)| id.clone());
        if let Some(id) = best {
            tx.execute(
                "UPDATE notes SET audio_path = ?2, duration_sec = MAX(duration_sec, ?3) WHERE id = ?1",
                params![id, path_s, duration],
            )?;
            free.remove(&id);
            rep.audio_attached += 1;
            continue;
        }
        let id = format!("rec-{start}");
        let title = format!("Recovered recording ({})", fmt_date(start));
        let n = tx.execute(
            "INSERT OR IGNORE INTO notes (id, title, created_at, updated_at, source, status, audio_path, duration_sec) VALUES (?1,?2,?3,?4,'recorded','draft',?5,?6)",
            params![id, title, start, end, path_s, duration],
        )?;
        if n > 0 {
            rep.from_recordings += 1;
            rep.recovered_titles.push(format!("{title} [recordings/, {duration}s audio, needs re-transcribe]"));
        }
    }
    Ok(())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn fmt_date(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|d| d.format("%b %-d, %-I:%M %p").to_string())
        .unwrap_or_else(|| "unknown date".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let mut b = [0u8; 6];
        let _ = getrandom::getrandom(&mut b);
        let d = std::env::temp_dir().join(format!(
            "glyph-rcv-{tag}-{}",
            b.iter().map(|x| format!("{x:02x}")).collect::<String>()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const SCHEMA: &str = include_str!("../../migrations/0001_init.sql");

    fn fresh_db(path: &Path) -> Connection {
        let c = Connection::open(path).unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c
    }

    fn n(c: &Connection, sql: &str) -> i64 {
        c.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn parses_exports_round_trip() {
        let md = "# R&S\n\n## Summary\n\nTalked costs.\n\n## Key points\n\n- one\n- two\n\n## Action items\n\n- [ ] Send deck — **Khush** _(due Friday)_\n- [ ] Plain item\n\n## Your notes\n\nscratch here\n\n---\n_Generated by claude-haiku-4-5._\n";
        let p = parse_notes_md(md);
        assert_eq!(p.title.as_deref(), Some("R&S"));
        assert_eq!(p.summary, "Talked costs.");
        assert_eq!(p.key_points, vec!["one", "two"]);
        assert_eq!(p.action_items[0], ("Send deck".into(), Some("Khush".into()), Some("Friday".into())));
        assert_eq!(p.action_items[1], ("Plain item".into(), None, None));
        assert_eq!(p.scratch, "scratch here");
        assert_eq!(p.model.as_deref(), Some("claude-haiku-4-5"));

        let t = "MV — transcript\n\n[0:00–0:02] (en) hello there\n[1:05–1:07] (गली) keep parens\n[2:00–2:01] no lang\n";
        let (title, segs) = parse_transcript(t);
        assert_eq!(title.as_deref(), Some("MV"));
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0].lang.as_deref(), Some("en"));
        assert_eq!(segs[1].start_ms, 65_000);
        assert_eq!(segs[1].text, "(गली) keep parens");
        assert_eq!(segs[2].lang, None);
    }

    /// Reproduces the incident: live DB with 0 notes + orphans, a backup that
    /// still has the notes, meeting folders (one duplicating an orphan under a
    /// different id), and a stray recording.
    #[test]
    fn rebuilds_notes_without_duplicates_and_is_idempotent() {
        let d = tmp("full");
        std::fs::create_dir_all(d.join("backups")).unwrap();
        std::fs::create_dir_all(d.join("recordings")).unwrap();

        // Backup: note A with 2 segments, generated notes, 1 action item.
        {
            let b = fresh_db(&d.join("backups/glyph-100.db"));
            b.execute_batch(
                "INSERT INTO notes (id,title,created_at,updated_at,source,status) VALUES ('A','Alpha',1000,1000,'recorded','ready');
                 INSERT INTO segments VALUES ('a0','A',0,0,1000,'alpha meeting first line spoken about budgets and the launch plan','en');
                 INSERT INTO segments VALUES ('a1','A',1,1000,2000,'second','en');
                 INSERT INTO generated_notes VALUES ('A','{\"summary\":\"s\"}','m',1500);
                 INSERT INTO action_items (id,note_id,text,source) VALUES ('ai1','A','do it','ai');",
            )
            .unwrap();
        }
        // Folder for A (same id, must not duplicate), folder B (new), folder C
        // whose transcript equals orphan X's segments.
        for (id, body) in [
            ("A", "Alpha — transcript\n\n[0:00–0:01] (en) alpha meeting first line spoken about budgets and the launch plan\n"),
            ("B", "Beta — transcript\n\n[0:00–0:03] (hi) beta has its own words here about hiring a designer next month\n"),
            ("C", "Gamma — transcript\n\n[0:00–0:03] orphan words that were spoken here, about the Bali itinerary and visas\n"),
        ] {
            std::fs::create_dir_all(d.join("meetings").join(id)).unwrap();
            std::fs::write(d.join("meetings").join(id).join("transcript.txt"), body).unwrap();
        }
        std::fs::write(
            d.join("meetings/B/notes.md"),
            "# Beta\n\n## Summary\n\nB sum\n\n## Action items\n\n- [ ] ship\n\n---\n_Generated by gpt-4o-mini._\n",
        )
        .unwrap();
        // Unreferenced recording with a minimal WAV header (byte rate 32000).
        let mut wav = vec![0u8; 44];
        wav[28..32].copy_from_slice(&32000u32.to_le_bytes());
        wav.extend(vec![0u8; 64000]);
        std::fs::write(d.join("recordings/rec-1000000000000.wav"), &wav).unwrap();

        // Live DB: 0 notes, orphans for X (dup of C) and Y (unique).
        let live_p = d.join("glyph.db");
        let mut live = fresh_db(&live_p);
        live.execute_batch(
            "PRAGMA foreign_keys=OFF;
             INSERT INTO segments VALUES ('x0','X',0,0,1,'orphan words that were spoken here, about the Bali itinerary and visas','en');
             INSERT INTO segments VALUES ('y0','Y',0,0,9000,'unique orphan transcript text with enough words to count properly','en');
             INSERT INTO generated_notes VALUES ('Y','{}','m',2000);
             PRAGMA foreign_keys=ON;",
        )
        .unwrap();

        // Dry run changes nothing.
        let dry = recover(&mut live, &d, false).unwrap();
        assert_eq!(n(&live, "SELECT COUNT(*) FROM notes"), 0);
        assert_eq!(dry.notes_after, 5);

        let r = recover(&mut live, &d, true).unwrap();
        assert_eq!(r.from_backups, 1, "{r}");
        assert_eq!(r.from_meeting_folders, 2, "{r}"); // B, C
        assert_eq!(r.from_orphans, 1, "{r}"); // Y only; X duplicates C
        assert_eq!(r.from_recordings, 1, "{r}");
        assert_eq!(r.duplicates_skipped, 1, "{r}");
        assert_eq!(r.notes_after, 5);
        // A came from the backup, not re-imported from its folder.
        assert_eq!(n(&live, "SELECT COUNT(*) FROM segments WHERE note_id='A'"), 2);
        assert_eq!(n(&live, "SELECT COUNT(*) FROM action_items WHERE note_id='A'"), 1);
        assert_eq!(n(&live, "SELECT COUNT(*) FROM action_items WHERE note_id='B'"), 1);
        assert_eq!(n(&live, "SELECT COUNT(*) FROM generated_notes WHERE note_id='B'"), 1);
        assert_eq!(n(&live, "SELECT duration_sec FROM notes WHERE id='rec-1000000000000'"), 2);
        // On a v1 schema (no deleted_at) the duplicate X is left untouched.
        assert_eq!(
            n(&live, "SELECT COUNT(*) FROM segments WHERE note_id NOT IN (SELECT id FROM notes)"),
            1
        );

        // Second run is a no-op.
        let again = recover(&mut live, &d, true).unwrap();
        assert_eq!(again.notes_before, again.notes_after);
        assert_eq!(again.segments_added + again.generated_added + again.action_items_added, 0);
    }

    #[test]
    fn duplicate_orphan_goes_to_trash_on_current_schema() {
        let d = tmp("dup");
        std::fs::create_dir_all(d.join("meetings/C")).unwrap();
        // Proofread re-save: mostly the same words, a few differ.
        std::fs::write(
            d.join("meetings/C/transcript.txt"),
            "C — transcript\n\n[0:00–0:03] so we leave at eleven and handle the bookings tonight with the contact group\n",
        )
        .unwrap();
        let mut live = fresh_db(&d.join("glyph.db"));
        live.execute_batch(include_str!("../../migrations/0002_soft_delete.sql")).unwrap();
        live.execute_batch(
            "PRAGMA foreign_keys=OFF;
             INSERT INTO segments VALUES ('x0','X',0,0,1,'so we leave at eleven and handle bookings tonight with contact group','hi');
             PRAGMA foreign_keys=ON;",
        )
        .unwrap();
        let r = recover(&mut live, &d, true).unwrap();
        assert_eq!(r.duplicates_skipped, 1, "{r}");
        assert_eq!(n(&live, "SELECT COUNT(*) FROM notes WHERE deleted_at IS NULL"), 1);
        assert_eq!(n(&live, "SELECT COUNT(*) FROM notes WHERE id='X' AND deleted_at IS NOT NULL"), 1);
        assert_eq!(n(&live, "SELECT COUNT(*) FROM segments WHERE note_id NOT IN (SELECT id FROM notes)"), 0);
    }
}
