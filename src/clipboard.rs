use std::thread;
use std::time::Duration;

use cosmic::iced::futures;
use tokio::sync::mpsc;

use wayland_clipboard_listener::{WlClipboardPasteStream, WlListenType};

const SECRET_HINTS: &[&str] = &[
    "x-kde-passwordManagerHint",
    "x-secret-service-item",
];

const TEXT_MIMES: &[&str] = &[
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "TEXT",
    "STRING",
];

/// Returns a `Stream<Item = String>` that yields new clipboard text entries.
/// Spawns a dedicated OS thread for the blocking Wayland listener.
pub fn clipboard_stream() -> impl futures::Stream<Item = String> + Send {
    let (tx, rx) = mpsc::unbounded_channel();

    thread::Builder::new()
        .name("clipboard-listener".into())
        .spawn(move || listener_loop(tx))
        .expect("failed to spawn clipboard listener thread");

    futures::stream::unfold(rx, |mut rx| async move {
        let text = rx.recv().await?;
        Some((text, rx))
    })
}

fn listener_loop(tx: mpsc::UnboundedSender<String>) {
    loop {
        if tx.is_closed() {
            return;
        }
        match run_listener(&tx) {
            Ok(()) => return,
            Err(e) => {
                tracing::error!("clipboard listener error, restarting in 1s: {e}");
                thread::sleep(Duration::from_secs(1));
            }
        }
    }
}

fn run_listener(tx: &mpsc::UnboundedSender<String>) -> anyhow::Result<()> {
    let mut stream = WlClipboardPasteStream::init(WlListenType::ListenOnCopy)
        .map_err(|e| anyhow::anyhow!("clipboard stream init failed: {e:?}"))?;

    stream.set_priority(
        TEXT_MIMES
            .iter()
            .map(|s| (*s).to_string())
            .collect::<Vec<_>>(),
    );

    for msg_result in stream.paste_stream() {
        if tx.is_closed() {
            return Ok(());
        }

        let msg = match msg_result {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!("clipboard message error: {e:?}");
                continue;
            }
        };

        if is_secret(&msg.mime_types) {
            tracing::debug!("skipping secret/password clipboard entry");
            continue;
        }

        if !has_text_mime(&msg.mime_types) {
            continue;
        }

        // msg.context.context is Vec<u8> — the raw clipboard bytes
        if let Ok(text) = String::from_utf8(msg.context.context) {
            if !text.trim().is_empty() && tx.send(text).is_err() {
                return Ok(());
            }
        }
    }

    Ok(())
}

fn is_secret(mime_types: &[String]) -> bool {
    mime_types
        .iter()
        .any(|m| SECRET_HINTS.iter().any(|hint| m.contains(hint)))
}

fn has_text_mime(mime_types: &[String]) -> bool {
    mime_types
        .iter()
        .any(|m| TEXT_MIMES.iter().any(|t| m.contains(t)))
}
