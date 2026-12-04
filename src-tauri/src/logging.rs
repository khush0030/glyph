//! Persistent log file + panic hook.
//!
//! Logs go to `~/Library/Logs/Glyph/glyph.log` (and stderr in dev). The file
//! rotates by size: at `MAX_BYTES` it becomes `glyph.1.log`, older ones shift
//! up, and only `KEEP` rotated files are kept. A panic hook writes the panic
//! message + location to the same log before the default hook runs, so a crash
//! leaves a trace even without a macOS crash report.
//!
//! Never log secrets: API keys / OAuth tokens live in the Keychain and must not
//! be passed to `tracing` macros (CLAUDE.md hard rule 1).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::prelude::*;

const FILE_NAME: &str = "glyph.log";
const MAX_BYTES: u64 = 5 * 1024 * 1024;
const KEEP: usize = 3;

/// Size-rotating append-only log file.
pub struct RollingFile {
    dir: PathBuf,
    max_bytes: u64,
    keep: usize,
    file: Option<File>,
    size: u64,
}

impl RollingFile {
    pub fn open(dir: &Path, max_bytes: u64, keep: usize) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let mut rf = Self {
            dir: dir.to_path_buf(),
            max_bytes,
            keep,
            file: None,
            size: 0,
        };
        rf.reopen()?;
        Ok(rf)
    }

    fn path(&self, n: usize) -> PathBuf {
        if n == 0 {
            self.dir.join(FILE_NAME)
        } else {
            self.dir.join(format!("glyph.{n}.log"))
        }
    }

    fn reopen(&mut self) -> io::Result<()> {
        let f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path(0))?;
        self.size = f.metadata().map(|m| m.len()).unwrap_or(0);
        self.file = Some(f);
        Ok(())
    }

    fn rotate(&mut self) -> io::Result<()> {
        self.file = None;
        // Drop the oldest, shift the rest up: glyph.2 → glyph.3, …, glyph → glyph.1.
        let _ = fs::remove_file(self.path(self.keep));
        for n in (0..self.keep).rev() {
            let from = self.path(n);
            if from.exists() {
                fs::rename(&from, self.path(n + 1))?;
            }
        }
        self.reopen()
    }
}

impl Write for RollingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.size > 0 && self.size + buf.len() as u64 > self.max_bytes {
            // A failed rotation must not stop logging: keep appending.
            if let Err(e) = self.rotate() {
                eprintln!("glyph: log rotation failed: {e}");
                if self.file.is_none() {
                    self.reopen()?;
                }
            }
        }
        let f = self
            .file
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::Other, "log file closed"))?;
        let n = f.write(buf)?;
        self.size += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.file.as_mut() {
            Some(f) => f.flush(),
            None => Ok(()),
        }
    }
}

/// Shared handle so both the tracing layer and the panic hook write the file.
#[derive(Clone)]
pub struct SharedLog(Arc<Mutex<RollingFile>>);

/// One write call; a poisoned lock still writes (logging must never panic).
pub struct LogGuard(SharedLog);

impl Write for LogGuard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut g = self.0 .0.lock().unwrap_or_else(|p| p.into_inner());
        g.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        let mut g = self.0 .0.lock().unwrap_or_else(|p| p.into_inner());
        g.flush()
    }
}

impl<'a> MakeWriter<'a> for SharedLog {
    type Writer = LogGuard;
    fn make_writer(&'a self) -> Self::Writer {
        LogGuard(self.clone())
    }
}

/// `~/Library/Logs/Glyph`.
pub fn log_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Logs/Glyph"))
}

/// Install the tracing subscriber (stderr + rotating file) and the panic hook.
/// Falls back to stderr-only if the log dir can't be created.
pub fn init() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "glyph=info".into());
    let file = log_dir().and_then(|d| match RollingFile::open(&d, MAX_BYTES, KEEP) {
        Ok(f) => Some(SharedLog(Arc::new(Mutex::new(f)))),
        Err(e) => {
            eprintln!("glyph: could not open log file in {}: {e}", d.display());
            None
        }
    });
    let stderr_layer = tracing_subscriber::fmt::layer().with_writer(io::stderr);
    let file_layer = file.clone().map(|f| {
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(f)
    });
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(stderr_layer)
        .with(file_layer)
        .try_init();

    install_panic_hook(file);
    tracing::info!(
        "Glyph {} starting (pid {})",
        env!("CARGO_PKG_VERSION"),
        std::process::id()
    );
}

fn install_panic_hook(file: Option<SharedLog>) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let line = format_panic(info);
        // Write straight to the file too: the panicking thread may hold a
        // tracing span or the process may abort before the subscriber flushes.
        if let Some(f) = &file {
            let mut w = f.make_writer();
            let _ = writeln!(w, "{} PANIC {line}", chrono::Local::now().to_rfc3339());
            let _ = w.flush();
        }
        tracing::error!("PANIC {line}");
        default(info);
    }));
}

fn format_panic(info: &std::panic::PanicHookInfo<'_>) -> String {
    let msg = info
        .payload()
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| info.payload().downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "<non-string panic payload>".into());
    let loc = info
        .location()
        .map(|l| format!("{}:{}", l.file(), l.line()))
        .unwrap_or_else(|| "<unknown>".into());
    let thread = std::thread::current()
        .name()
        .unwrap_or("<unnamed>")
        .to_string();
    format!("thread '{thread}' at {loc}: {msg}")
}

/// Frontend errors (error boundary, unhandled rejections) → the log file.
/// Truncated so a giant payload can't flood the log.
#[tauri::command]
pub fn log_client_error(source: String, message: String) {
    let clip = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    tracing::error!("frontend [{}]: {}", clip(&source, 40), clip(&message, 2000));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("glyph-log-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn appends_and_rotates_by_size() {
        let d = tmpdir("rotate");
        let mut rf = RollingFile::open(&d, 10, 2).unwrap();
        rf.write_all(b"aaaaaaaa\n").unwrap(); // 9 bytes
        rf.write_all(b"bbbbbbbb\n").unwrap(); // would exceed 10 → rotate
        rf.write_all(b"cccccccc\n").unwrap(); // rotate again
        rf.write_all(b"dddddddd\n").unwrap(); // rotate, oldest dropped
        rf.flush().unwrap();
        assert_eq!(fs::read_to_string(d.join("glyph.log")).unwrap(), "dddddddd\n");
        assert_eq!(fs::read_to_string(d.join("glyph.1.log")).unwrap(), "cccccccc\n");
        assert_eq!(fs::read_to_string(d.join("glyph.2.log")).unwrap(), "bbbbbbbb\n");
        assert!(!d.join("glyph.3.log").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn reopen_continues_existing_file() {
        let d = tmpdir("reopen");
        {
            let mut rf = RollingFile::open(&d, 1024, 2).unwrap();
            rf.write_all(b"one\n").unwrap();
        }
        let mut rf = RollingFile::open(&d, 1024, 2).unwrap();
        rf.write_all(b"two\n").unwrap();
        assert_eq!(fs::read_to_string(d.join("glyph.log")).unwrap(), "one\ntwo\n");
        let _ = fs::remove_dir_all(&d);
    }
}
