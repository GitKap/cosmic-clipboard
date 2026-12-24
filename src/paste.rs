use std::io;
use std::sync::mpsc as std_mpsc;
use std::thread;
use std::time::Duration;

use tokio::sync::oneshot;
use wl_clipboard_rs::copy::{MimeSource, MimeType, Options, Source};

use crate::content::{Clip, Kind, TEXT_MIMES};

#[derive(Debug)]
pub enum PasteError {
    ClipboardError(String),
    YdotoolNotFound,
    ProcessError(io::Error),
}

impl std::fmt::Display for PasteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PasteError::ClipboardError(e) => write!(f, "clipboard error: {e}"),
            PasteError::YdotoolNotFound => {
                write!(f, "ydotool not found — press Ctrl+V to paste")
            }
            PasteError::ProcessError(e) => write!(f, "ydotool process error: {e}"),
        }
    }
}

impl std::error::Error for PasteError {}

/// Put a history entry on the clipboard with every MIME type it needs (a file
/// entry is offered as files, not as text), served from a background thread.
///
/// The returned receiver fires once this process stops owning the clipboard
/// (someone copied something else). A short-lived process must stay alive
/// until then, or the clipboard empties when it exits.
pub fn set_clipboard(clip: &Clip) -> Result<oneshot::Receiver<()>, PasteError> {
    let sources: Vec<MimeSource> = clip
        .offers()
        .into_iter()
        .map(|(mime, data)| MimeSource {
            source: Source::Bytes(data.into_boxed_slice()),
            mime_type: if mime == TEXT_MIMES[0] {
                // Adds text/plain, UTF8_STRING, STRING and TEXT as well.
                MimeType::Text
            } else {
                MimeType::Specific(mime.to_string())
            },
        })
        .collect();

    let (ready_tx, ready_rx) = std_mpsc::sync_channel(1);
    let (done_tx, done_rx) = oneshot::channel();
    thread::Builder::new()
        .name("clipboard-source".into())
        .spawn(move || {
            // We serve on this thread ourselves, hence "foreground".
            let mut opts = Options::new();
            opts.foreground(true);
            match opts.prepare_copy_multi(sources) {
                Ok(prepared) => {
                    let _ = ready_tx.send(Ok(()));
                    if let Err(e) = prepared.serve() {
                        tracing::warn!("serving clipboard failed: {e}");
                    }
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e.to_string()));
                }
            }
            let _ = done_tx.send(());
        })
        .map_err(|e| PasteError::ClipboardError(e.to_string()))?;

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(done_rx),
        Ok(Err(e)) => Err(PasteError::ClipboardError(e)),
        Err(_) => Err(PasteError::ClipboardError("clipboard thread died".into())),
    }
}

/// Simulate Ctrl+V (Ctrl+Shift+V in a terminal) via ydotool. Use after setting clipboard and closing popup.
/// Images always use Ctrl+V: terminals paste only text themselves, but programs
/// running in them (Claude Code, for one) read an image on Ctrl+V.
/// Tries key name "ctrl+v" first to avoid some versions typing "2442" from keycodes.
pub async fn simulate_paste_key(kind: Kind) -> Result<(), PasteError> {
    tokio::time::sleep(Duration::from_millis(150)).await;

    // Terminals paste with Ctrl+Shift+V; a plain Ctrl+V reaches the shell as
    // a literal character there.
    let app_id = tokio::task::spawn_blocking(crate::focus::active_app_id)
        .await
        .ok()
        .flatten();
    let terminal = kind != Kind::Image && app_id.as_deref().is_some_and(crate::focus::is_terminal);
    tracing::info!(app_id = app_id.as_deref().unwrap_or("?"), shift = terminal, "pasting");

    // Prefer key name to avoid parsers that interpret "29:1" as keys 2,9 etc. ("2442" bug)
    let combo = if terminal { "ctrl+shift+v" } else { "ctrl+v" };
    let result = tokio::process::Command::new("ydotool")
        .args(["key", combo])
        .output()
        .await;

    match result {
        Ok(output) if output.status.success() => return Ok(()),
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            tracing::debug!("ydotool key {combo} failed ({}): {stderr}, trying keycodes", output.status);
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(PasteError::YdotoolNotFound),
        Err(e) => return Err(PasteError::ProcessError(e)),
    }

    // Fallback: evdev keycodes 29 = KEY_LEFTCTRL, 42 = KEY_LEFTSHIFT, 47 = KEY_V
    let codes: &[&str] = if terminal {
        &["key", "29:1", "42:1", "47:1", "47:0", "42:0", "29:0"]
    } else {
        &["key", "29:1", "47:1", "47:0", "29:0"]
    };
    match tokio::process::Command::new("ydotool")
        .args(codes)
        .output()
        .await
    {
        Ok(output) => {
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                tracing::warn!("ydotool exited with {}: {stderr}", output.status);
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(PasteError::YdotoolNotFound),
        Err(e) => Err(PasteError::ProcessError(e)),
    }
}

pub fn check_ydotool_available() -> bool {
    std::process::Command::new("ydotool")
        .arg("--help")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok()
}

pub fn check_uinput_accessible() -> bool {
    std::path::Path::new("/dev/uinput").exists()
}
