use std::fs;
use std::io;
use std::path::PathBuf;

use cosmic_clipboard::{applet, overlay, paste, storage};
use tracing_subscriber::prelude::*;

fn default_log_path() -> Option<PathBuf> {
    dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .map(|d| d.join("cosmic-clipboard").join("cosmic-clipboard.log"))
}

/// Initialize tracing. Returns a guard that must be kept alive when file logging is used.
fn init_logging() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let filter = tracing_subscriber::EnvFilter::from_default_env()
        .add_directive(tracing::Level::WARN.into());

    let stderr_layer = tracing_subscriber::fmt::layer()
        .with_writer(io::stderr)
        .with_target(true)
        .with_filter(filter.clone());

    if let Ok(log_spec) = std::env::var("COSMIC_CLIPBOARD_LOG") {
        let path = if log_spec == "1" || log_spec.is_empty() {
            default_log_path().unwrap_or_else(|| PathBuf::from("/tmp/cosmic-clipboard.log"))
        } else {
            PathBuf::from(log_spec)
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        match fs::OpenOptions::new().create(true).append(true).open(&path) {
            Ok(file) => {
                let (non_blocking, guard) = tracing_appender::non_blocking(file);
                let file_layer = tracing_subscriber::fmt::layer()
                    .with_writer(non_blocking)
                    .with_ansi(false)
                    .with_target(true)
                    .with_filter(filter);
                tracing_subscriber::registry()
                    .with(stderr_layer)
                    .with(file_layer)
                    .init();
                tracing::info!(path = %path.display(), "logging to file (COSMIC_CLIPBOARD_LOG set)");
                Some(guard)
            }
            Err(e) => {
                tracing_subscriber::registry().with(stderr_layer).init();
                eprintln!("cosmic-clipboard: could not open log file {}: {}", path.display(), e);
                None
            }
        }
    } else {
        tracing_subscriber::registry().with(stderr_layer).init();
        None
    }
}

fn main() -> cosmic::iced::Result {
    let _log_guard = init_logging();

    if std::env::args().any(|arg| arg == "--version" || arg == "-V") {
        eprintln!("cosmic-clipboard {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    if std::env::args().any(|arg| arg == "--toggle") {
        if overlay::try_close_existing() {
            return Ok(());
        }
        let storage = storage::shared_storage().expect("failed to initialize clipboard storage");
        return overlay::run(storage);
    }

    warn_runtime_issues();

    let storage = storage::shared_storage().expect("failed to initialize clipboard storage");
    cosmic::applet::run::<applet::ClipboardApplet>(storage)
}

fn warn_runtime_issues() {
    if !paste::check_uinput_accessible() {
        tracing::warn!(
            "/dev/uinput is not accessible — ydotool paste simulation may not work. \
             See README for setup instructions."
        );
    }
    if !paste::check_ydotool_available() {
        tracing::warn!(
            "ydotool not found in PATH — paste simulation will fall back to clipboard-only mode. \
             Install with: sudo apt install ydotool"
        );
    }
}
