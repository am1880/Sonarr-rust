//! Logging, as upstream's `NzbDroneLogger` + `ReconfigureLogging` set it up:
//!
//! * console at the effective console level, upstream's layout
//!   (`[Info] Bootstrap: message `) or CLEF JSON (`ConsoleLogFormat=Clef`);
//! * `<data>/logs/sonarr.txt` (Info and up, when `LogLevel` is Info or more
//!   verbose), `sonarr.debug.txt` (when Debug or Trace) and `sonarr.trace.txt`
//!   (when Trace), each rolled at `LogSizeLimit` MB keeping `LogRotate`
//!   archives, line layout `yyyy-MM-dd HH:mm:ss.f|Level|Logger|message`;
//! * every rendered line is passed through [`cleanse`] (upstream's
//!   `CleanseLogMessage`) before it reaches console or file;
//! * events of other crates (`sqlx`, `hyper`, ...) only from Warn up, as
//!   upstream filters `System.*` / `Microsoft.*`; with `LogSql` the
//!   `sqlx::query` statements pass at the configured level.
//!
//! * once the databases are open, Info and up to the `Logs` table of
//!   `logs.db` ([`database`], upstream's `DatabaseTarget`).
//!
//! Lines are written by one background thread, so logging never blocks the
//! async runtime on file I/O. [`LogGuard::flush`] waits for it to drain.

pub mod cleanse;
pub mod database;
pub mod rolling;

pub use database::{attach as attach_log_database, detach as detach_log_database};

use std::fmt::{self, Write as _};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::Duration;

use chrono::{Local, Timelike, Utc};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::Layer;

use crate::config::{AppConfig, ConsoleLogFormat, LogLevel};
use rolling::RollingFile;

/// Upstream's file names, the level each needs, and its minimum level as set
/// by `ReconfigureLogging` (`appFileInfo` is Info-only even at Trace).
const FILES: [(&str, LogLevel); 3] = [
    ("sonarr.txt", LogLevel::Info),
    ("sonarr.debug.txt", LogLevel::Debug),
    ("sonarr.trace.txt", LogLevel::Trace),
];

const QUEUE_CAPACITY: usize = 8192;
const MEGABYTE: u64 = 1024 * 1024;

/// What to log where; built from [`AppConfig`].
#[derive(Debug, Clone)]
pub struct LogSettings {
    pub console_level: LogLevel,
    pub console_format: ConsoleLogFormat,
    /// `LogLevel` (files).
    pub file_level: LogLevel,
    pub log_folder: PathBuf,
    pub rotate: usize,
    pub size_limit_mb: u64,
    pub log_sql: bool,
}

impl LogSettings {
    pub fn from_config(config: &AppConfig, log_folder: PathBuf) -> Self {
        Self {
            console_level: config.effective_console_log_level(),
            console_format: config.console_log_format,
            file_level: config.log_level,
            log_folder,
            rotate: usize::try_from(config.log_rotate).unwrap_or(0),
            // NLog treats a non-positive ArchiveAboveSize as "never archive";
            // keep the files bounded instead and use the 1 MB default.
            size_limit_mb: u64::try_from(config.log_size_limit)
                .ok()
                .filter(|v| *v > 0)
                .unwrap_or(1),
            log_sql: config.log_sql,
        }
    }

    /// Minimum level of each file target, or `None` when it is off.
    fn file_minimums(&self) -> [Option<LogLevel>; 3] {
        FILES.map(|(_, needs)| (self.file_level <= needs).then_some(needs))
    }
}

enum Msg {
    Console(String),
    File(usize, String),
    Flush(SyncSender<()>),
}

/// Keeps the writer thread reachable; flush before exiting.
#[derive(Debug, Clone)]
pub struct LogGuard {
    sender: SyncSender<Msg>,
}

impl LogGuard {
    /// Waits (up to 5 s) until every line logged so far is written.
    pub fn flush(&self) {
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        if self.sender.send(Msg::Flush(ack_tx)).is_ok() {
            let _ = ack_rx.recv_timeout(Duration::from_secs(5));
        }
    }
}

/// Installs the global subscriber. Fails if one is already installed.
pub fn init(settings: &LogSettings) -> anyhow::Result<LogGuard> {
    let (layer, guard) = build_layer(settings)?;
    tracing_subscriber::registry().with(layer).try_init()?;
    Ok(guard)
}

fn build_layer(settings: &LogSettings) -> anyhow::Result<(SonarrLayer, LogGuard)> {
    let minimums = settings.file_minimums();
    let files: Vec<RollingFile> = FILES
        .iter()
        .map(|(name, _)| {
            RollingFile::new(
                settings.log_folder.join(name),
                settings.size_limit_mb * MEGABYTE,
                settings.rotate,
            )
        })
        .collect();
    std::fs::create_dir_all(&settings.log_folder)?;

    let (sender, receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
    std::thread::Builder::new()
        .name("log-writer".into())
        .spawn(move || writer_thread(receiver, files))?;

    let layer = SonarrLayer {
        sender: sender.clone(),
        console_level: settings.console_level,
        console_format: settings.console_format,
        file_minimums: minimums,
        log_sql: settings.log_sql,
    };
    Ok((layer, LogGuard { sender }))
}

fn writer_thread(receiver: Receiver<Msg>, mut files: Vec<RollingFile>) {
    let mut file_errors = vec![false; files.len()];
    while let Ok(msg) = receiver.recv() {
        match msg {
            Msg::Console(line) => {
                let mut out = std::io::stdout().lock();
                let _ = out.write_all(line.as_bytes());
                let _ = out.flush();
            }
            Msg::File(index, line) => {
                if let Some(file) = files.get_mut(index) {
                    match file.write(line.as_bytes()) {
                        Ok(()) => file_errors[index] = false,
                        Err(e) if !file_errors[index] => {
                            file_errors[index] = true;
                            eprintln!("failed to write log file: {e}");
                        }
                        Err(_) => {}
                    }
                }
            }
            Msg::Flush(ack) => {
                for file in &mut files {
                    let _ = file.flush();
                }
                let _ = std::io::stdout().flush();
                let _ = ack.send(());
            }
        }
    }
}

struct SonarrLayer {
    sender: SyncSender<Msg>,
    console_level: LogLevel,
    console_format: ConsoleLogFormat,
    file_minimums: [Option<LogLevel>; 3],
    log_sql: bool,
}

fn nlog_level(level: &Level) -> LogLevel {
    match *level {
        Level::TRACE => LogLevel::Trace,
        Level::DEBUG => LogLevel::Debug,
        Level::INFO => LogLevel::Info,
        Level::WARN => LogLevel::Warn,
        _ => LogLevel::Error,
    }
}

/// NLog's level name as rendered by `${level}`.
fn level_name(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Trace => "Trace",
        LogLevel::Debug => "Debug",
        LogLevel::Info => "Info",
        LogLevel::Warn => "Warn",
        LogLevel::Error => "Error",
        LogLevel::Fatal => "Fatal",
        LogLevel::Off => "Off",
    }
}

impl SonarrLayer {
    /// The lowest level any target wants for events of `target`.
    fn target_floor(&self, target: &str) -> LogLevel {
        let ours = target.starts_with("sonarr");
        let sql = self.log_sql && target.starts_with("sqlx::query");
        if ours || sql {
            LogLevel::Trace
        } else {
            LogLevel::Warn
        }
    }

    fn passes(&self, target: &str, level: LogLevel, min: LogLevel) -> bool {
        level >= min && level >= self.target_floor(target)
    }

    fn lowest_minimum(&self) -> LogLevel {
        self.file_minimums
            .iter()
            .flatten()
            .copied()
            .chain([self.console_level, LogLevel::Info])
            .min()
            .unwrap_or(LogLevel::Off)
    }
}

impl<S: Subscriber> Layer<S> for SonarrLayer {
    fn enabled(&self, metadata: &Metadata<'_>, _ctx: Context<'_, S>) -> bool {
        let level = nlog_level(metadata.level());
        // Spans are not rendered; let them through cheaply so that events
        // inside them are still seen.
        metadata.is_span() || self.passes(metadata.target(), level, self.lowest_minimum())
    }

    fn max_level_hint(&self) -> Option<tracing_subscriber::filter::LevelFilter> {
        use tracing_subscriber::filter::LevelFilter;
        Some(match self.lowest_minimum() {
            LogLevel::Trace => LevelFilter::TRACE,
            LogLevel::Debug => LevelFilter::DEBUG,
            LogLevel::Info => LevelFilter::INFO,
            LogLevel::Warn => LevelFilter::WARN,
            LogLevel::Error | LogLevel::Fatal => LevelFilter::ERROR,
            LogLevel::Off => LevelFilter::OFF,
        })
    }

    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let metadata = event.metadata();
        let level = nlog_level(metadata.level());
        let target = metadata.target();
        let to_console = self.passes(target, level, self.console_level);
        let to_db = database::wanted(target, level) && self.passes(target, level, LogLevel::Info);
        let files: Vec<usize> = self
            .file_minimums
            .iter()
            .enumerate()
            .filter_map(|(i, min)| match min {
                Some(min) if self.passes(target, level, *min) => Some(i),
                _ => None,
            })
            .collect();
        if !to_console && files.is_empty() && !to_db {
            return;
        }

        let mut visitor = MessageVisitor::default();
        event.record(&mut visitor);
        let message = visitor.finish();
        let logger = logger_name(target);

        if to_console {
            let line = match self.console_format {
                ConsoleLogFormat::Standard => cleanse::cleanse_rendered(&message, |m| {
                    format!("[{}] {logger}: {m} ", level_name(level))
                }),
                ConsoleLogFormat::Clef => {
                    cleanse::cleanse_rendered(&message, |m| clef_line(level, logger, m))
                }
            };
            let _ = self.sender.send(Msg::Console(line + "\n"));
        }
        if to_db {
            database::enqueue(logger, level_name(level), cleanse::cleanse(&message));
        }
        if !files.is_empty() {
            let date = file_timestamp();
            let line = cleanse::cleanse_rendered(&message, |m| {
                format!("{date}|{}|{logger}|{m}", level_name(level))
            }) + "\n";
            for index in files {
                let _ = self.sender.send(Msg::File(index, line.clone()));
            }
        }
    }
}

/// Upstream's logger names are class names (`Bootstrap`, `MigrationController`);
/// ours are the last segment of the tracing target (the module).
fn logger_name(target: &str) -> &str {
    target.rsplit("::").next().unwrap_or(target)
}

/// `${date:format=yyyy-MM-dd HH\:mm\:ss.f}` in local time.
fn file_timestamp() -> String {
    let now = Local::now();
    format!(
        "{}.{}",
        now.format("%Y-%m-%d %H:%M:%S"),
        now.nanosecond() % 1_000_000_000 / 100_000_000
    )
}

/// A compact CLEF event: `@t`, `@m`, `@l` (omitted for Information),
/// `SourceContext`.
fn clef_line(level: LogLevel, logger: &str, message: &str) -> String {
    let mut map = serde_json::Map::new();
    map.insert(
        "@t".into(),
        Utc::now()
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
            .into(),
    );
    map.insert("@m".into(), message.into());
    let clef_level = match level {
        LogLevel::Trace => Some("Verbose"),
        LogLevel::Debug => Some("Debug"),
        LogLevel::Info => None,
        LogLevel::Warn => Some("Warning"),
        LogLevel::Error => Some("Error"),
        LogLevel::Fatal | LogLevel::Off => Some("Fatal"),
    };
    if let Some(l) = clef_level {
        map.insert("@l".into(), l.into());
    }
    map.insert("SourceContext".into(), logger.into());
    serde_json::Value::Object(map).to_string()
}

/// Renders the `message` field followed by ` key=value` for other fields.
#[derive(Default)]
struct MessageVisitor {
    message: String,
    fields: String,
}

impl MessageVisitor {
    fn finish(self) -> String {
        if self.fields.is_empty() {
            self.message
        } else if self.message.is_empty() {
            self.fields.trim_start().to_string()
        } else {
            self.message + &self.fields
        }
    }
}

impl Visit for MessageVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
        } else if !field.name().starts_with("log.") {
            let _ = write!(self.fields, " {}={value}", field.name());
        }
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        let _ = write!(self.fields, " {}={value}", field.name());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
        } else if !field.name().starts_with("log.") {
            let _ = write!(self.fields, " {}={value:?}", field.name());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing::subscriber::with_default;

    fn settings(dir: &std::path::Path, file_level: LogLevel) -> LogSettings {
        LogSettings {
            console_level: LogLevel::Off,
            console_format: ConsoleLogFormat::Standard,
            file_level,
            log_folder: dir.to_path_buf(),
            rotate: 2,
            size_limit_mb: 1,
            log_sql: false,
        }
    }

    #[test]
    fn file_minimums_follow_reconfigure_logging() {
        let dir = std::path::Path::new("/x");
        assert_eq!(
            settings(dir, LogLevel::Info).file_minimums(),
            [Some(LogLevel::Info), None, None]
        );
        assert_eq!(
            settings(dir, LogLevel::Debug).file_minimums(),
            [Some(LogLevel::Info), Some(LogLevel::Debug), None]
        );
        assert_eq!(
            settings(dir, LogLevel::Trace).file_minimums(),
            [
                Some(LogLevel::Info),
                Some(LogLevel::Debug),
                Some(LogLevel::Trace)
            ]
        );
        assert_eq!(settings(dir, LogLevel::Warn).file_minimums(), [None; 3]);
    }

    #[test]
    fn writes_cleansed_lines_to_the_right_files() {
        let dir = tempfile::tempdir().unwrap();
        let (layer, guard) = build_layer(&settings(dir.path(), LogLevel::Debug)).unwrap();
        let subscriber = tracing_subscriber::registry().with(layer);
        with_default(subscriber, || {
            tracing::info!(target: "sonarr::startup", "calling http://x/api?apikey=topsecret1");
            tracing::debug!(target: "sonarr::startup", count = 3, "debug line");
            tracing::trace!(target: "sonarr::startup", "trace line");
            tracing::info!(target: "hyper::proto", "noisy dependency");
            tracing::warn!(target: "hyper::proto", "dependency warning");
        });
        guard.flush();
        let info = std::fs::read_to_string(dir.path().join("sonarr.txt")).unwrap();
        let debug = std::fs::read_to_string(dir.path().join("sonarr.debug.txt")).unwrap();
        assert!(!dir.path().join("sonarr.trace.txt").exists());

        assert!(info.contains("|Info|startup|calling http://x/api?apikey=(removed)\n"));
        assert!(!info.contains("topsecret1"));
        assert!(!info.contains("debug line"));
        assert!(!info.contains("noisy dependency"));
        assert!(info.contains("|Warn|proto|dependency warning"));
        assert!(debug.contains("|Debug|startup|debug line count=3"));
        assert!(!debug.contains("trace line"));

        // yyyy-MM-dd HH:mm:ss.f|
        let first = info.lines().next().unwrap();
        assert_eq!(first.as_bytes()[4], b'-');
        assert_eq!(first.as_bytes()[19], b'.');
        assert_eq!(first.as_bytes()[21], b'|');
    }

    #[test]
    fn clef_lines_are_json() {
        let line = clef_line(LogLevel::Warn, "Bootstrap", "hello");
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["@m"], "hello");
        assert_eq!(v["@l"], "Warning");
        assert_eq!(v["SourceContext"], "Bootstrap");
        let info: serde_json::Value =
            serde_json::from_str(&clef_line(LogLevel::Info, "A", "b")).unwrap();
        assert!(info.get("@l").is_none());
    }

    #[test]
    fn logger_names() {
        assert_eq!(logger_name("sonarr::startup"), "startup");
        assert_eq!(logger_name("sonarr"), "sonarr");
    }
}
