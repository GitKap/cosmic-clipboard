use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::thread;
use std::time::Duration;

use cosmic::iced::futures;
use tokio::sync::mpsc;

/// Event from the toggle listener when an external toggle request arrives (Super+V / --toggle).
#[derive(Debug, Clone, Copy)]
pub enum ToggleEvent {
    Toggle,
}

/// Spawns the toggle listener thread. Used by the stable subscription recipe so the stream
/// is not recreated every update (which would drop the channel and kill the listener).
pub fn spawn_listener(tx: mpsc::UnboundedSender<ToggleEvent>) {
    thread::Builder::new()
        .name("toggle-listener".into())
        .spawn(move || listener_loop(tx))
        .expect("failed to spawn toggle listener thread");
}

/// Returns a stream that yields [ToggleEvent::Toggle] when an external toggle arrives.
/// Prefer using the stable subscription recipe in the applet so the listener stays alive.
pub fn toggle_stream() -> impl futures::Stream<Item = ToggleEvent> + Send {
    let (tx, rx) = mpsc::unbounded_channel();
    spawn_listener(tx);
    futures::stream::unfold(rx, |mut rx| async move {
        let ev = rx.recv().await?;
        Some((ev, rx))
    })
}

fn listener_loop(tx: mpsc::UnboundedSender<ToggleEvent>) {
    loop {
        if tx.is_closed() {
            return;
        }
        match run_listener(&tx) {
            Ok(()) => return,
            Err(RunListenerError::BindInUse) => {
                tracing::info!(path = %socket_path(), pid = std::process::id(), "no socket (another instance is primary); panel click will still work");
                return;
            }
            Err(RunListenerError::Other(e)) => {
                tracing::error!("toggle socket error, retrying in 5s: {e}");
                thread::sleep(Duration::from_secs(5));
            }
        }
    }
}

enum RunListenerError {
    BindInUse,
    Other(anyhow::Error),
}

fn run_listener(tx: &mpsc::UnboundedSender<ToggleEvent>) -> Result<(), RunListenerError> {
    let path = socket_path();
    if let Some(parent) = std::path::Path::new(&path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Do NOT remove the socket file before bind: that would let a second process unlink
    // the first process's socket and then bind the same path, so both would run.
    let listener = loop {
        match UnixListener::bind(&path) {
            Ok(l) => break l,
            Err(e) if e.kind() == ErrorKind::AddrInUse => {
                // Another process has the socket. Try to connect to confirm we're second.
                if UnixStream::connect(&path).is_ok() {
                    return Err(RunListenerError::BindInUse);
                }
                // Stale socket (e.g. previous crash): remove and retry.
                let _ = std::fs::remove_file(&path);
                tracing::debug!(path = %path, "removed stale socket, retrying bind");
            }
            Err(e) => return Err(RunListenerError::Other(e.into())),
        }
    };
    tracing::info!(path = %path, pid = std::process::id(), "toggle listener started (primary)");

    for stream_result in listener.incoming() {
        if tx.is_closed() {
            return Ok(());
        }
        match stream_result {
            Ok(mut stream) => {
                stream
                    .set_read_timeout(Some(Duration::from_millis(200)))
                    .ok();
                let mut buf = [0u8; 1];
                match stream.read_exact(&mut buf) {
                    Ok(()) if buf[0] == b't' => {
                        tracing::debug!("toggle signal received (connection accepted)");
                        if tx.send(ToggleEvent::Toggle).is_err() {
                            return Ok(());
                        }
                    }
                    _ => {
                        tracing::debug!("socket connection without toggle byte, ignoring (alive check?)");
                    }
                }
            }
            Err(e) => {
                tracing::warn!("toggle socket accept error: {e}");
            }
        }
    }

    Ok(())
}

/// Socket path for toggle IPC. Uses a path derived from `$HOME` so that all processes
/// (e.g. one applet per panel/screen) see the same path and only one can bind.
pub fn socket_path() -> String {
    let dir = std::env::var("HOME")
        .ok()
        .map(|h| std::path::PathBuf::from(h).join(".local/state/cosmic-clipboard"))
        .or_else(|| {
            dirs::state_dir()
                .or_else(dirs::data_local_dir)
                .map(|d| d.join("cosmic-clipboard"))
        })
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
    dir.join("cosmic-clipboard.sock").display().to_string()
}

/// Send a toggle signal to a running applet instance.
pub fn send_toggle() -> anyhow::Result<()> {
    let path = socket_path();
    let mut stream = UnixStream::connect(&path)
        .map_err(|e| anyhow::anyhow!("could not connect to {path}: {e}"))?;
    stream.write_all(b"t")?;
    Ok(())
}
