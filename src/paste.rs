use std::io;
use std::time::Duration;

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

/// Set clipboard text only. Call this before closing the popup so the applet
/// still has focus (helps on Wayland). Then call `simulate_paste_key()` after
/// a short delay to send Ctrl+V.
pub fn set_clipboard_text(content: &str) -> Result<(), PasteError> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| PasteError::ClipboardError(e.to_string()))?;
    clipboard
        .set_text(content)
        .map_err(|e| PasteError::ClipboardError(e.to_string()))?;
    Ok(())
}

/// Simulate Ctrl+V via ydotool. Use after setting clipboard and closing popup.
/// Tries key name "ctrl+v" first to avoid some versions typing "2442" from keycodes.
pub async fn simulate_paste_key() -> Result<(), PasteError> {
    tokio::time::sleep(Duration::from_millis(150)).await;

    // Prefer key name to avoid parsers that interpret "29:1" as keys 2,9 etc. ("2442" bug)
    let key_args = ["key", "ctrl+v"];
    let result = tokio::process::Command::new("ydotool")
        .args(&key_args)
        .output()
        .await;

    match result {
        Ok(output) if output.status.success() => return Ok(()),
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            tracing::debug!("ydotool key ctrl+v failed ({}): {stderr}, trying keycodes", output.status);
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(PasteError::YdotoolNotFound),
        Err(e) => return Err(PasteError::ProcessError(e)),
    }

    // Fallback: evdev keycodes 29 = KEY_LEFTCTRL, 47 = KEY_V
    match tokio::process::Command::new("ydotool")
        .args(["key", "29:1", "47:1", "47:0", "29:0"])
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

pub async fn paste(content: &str) -> Result<(), PasteError> {
    set_clipboard_text(content)?;
    simulate_paste_key().await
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
