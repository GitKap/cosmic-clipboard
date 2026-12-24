//! Clipboard watcher built directly on `ext-data-control-v1`.
//!
//! It only ever *reads* offers; it never takes ownership of the selection.
//! For each new selection it reads one payload: the file list when a file
//! manager offers one, otherwise the best text type, otherwise an image.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::sync::mpsc as std_mpsc;
use std::thread;
use std::time::Duration;

use anyhow::Context;
use cosmic::iced::futures;
use tokio::sync::mpsc;
use wayland_client::backend::ObjectId;
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{event_created_child, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1 as device, ext_data_control_manager_v1 as manager,
    ext_data_control_offer_v1 as offer,
};

use crate::image_clip::{best_image_mime, read_image};
use crate::content::{
    best_text_mime, is_secret, parse_gnome_copied_files, parse_uri_list, Clip,
    GNOME_COPIED_FILES, URI_LIST,
};

/// Larger text selections are not kept in history.
const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Larger images are not kept in history.
const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
/// A source that does not finish writing in this time is skipped.
const READ_TIMEOUT: Duration = Duration::from_secs(2);
/// Browsers encode a copied image only when it is asked for, which takes longer.
const IMAGE_READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Returns a stream of new clipboard entries. Only one process per session
/// watches the clipboard (one applet runs per panel/monitor); the others wait
/// on a lock file and take over if the watcher exits.
pub fn clipboard_stream() -> impl futures::Stream<Item = Clip> + Send {
    let (tx, rx) = mpsc::unbounded_channel();

    thread::Builder::new()
        .name("clipboard-listener".into())
        .spawn(move || listener_loop(tx))
        .expect("failed to spawn clipboard listener thread");

    futures::stream::unfold(rx, |mut rx| async move {
        let clip = rx.recv().await?;
        Some((clip, rx))
    })
}

fn lock_path() -> PathBuf {
    dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("cosmic-clipboard")
        .join("listener.lock")
}

fn try_lock() -> Option<File> {
    let path = lock_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .ok()?;
    file.try_lock().ok().map(|()| file)
}

fn listener_loop(tx: mpsc::UnboundedSender<Clip>) {
    let mut logged_wait = false;
    let _lock = loop {
        if tx.is_closed() {
            return;
        }
        if let Some(lock) = try_lock() {
            break lock;
        }
        if !logged_wait {
            tracing::info!(pid = std::process::id(), "another instance watches the clipboard; standing by");
            logged_wait = true;
        }
        thread::sleep(Duration::from_secs(5));
    };
    tracing::info!(pid = std::process::id(), "watching the clipboard");

    loop {
        if tx.is_closed() {
            return;
        }
        if let Err(e) = run_listener(&tx) {
            tracing::error!("clipboard listener error, restarting in 1s: {e:#}");
            thread::sleep(Duration::from_secs(1));
        }
    }
}

#[derive(Default)]
struct State {
    seat: Option<wl_seat::WlSeat>,
    manager: Option<manager::ExtDataControlManagerV1>,
    /// MIME types announced so far for each live offer.
    offers: HashMap<ObjectId, Vec<String>>,
    /// The newest clipboard selection, not yet read.
    new_selection: Option<(offer::ExtDataControlOfferV1, Vec<String>)>,
    finished: bool,
}

fn run_listener(tx: &mpsc::UnboundedSender<Clip>) -> anyhow::Result<()> {
    let conn = Connection::connect_to_env().context("cannot connect to Wayland")?;
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());

    let mut state = State::default();
    queue.roundtrip(&mut state).context("registry roundtrip")?;
    let seat = state.seat.clone().context("no wl_seat")?;
    let mgr = state
        .manager
        .clone()
        .context("compositor does not offer ext_data_control_manager_v1")?;
    let dev = mgr.get_data_device(&seat, &qh, ());

    loop {
        if tx.is_closed() {
            dev.destroy();
            let _ = conn.flush();
            return Ok(());
        }
        queue.blocking_dispatch(&mut state).context("dispatch")?;
        if state.finished {
            anyhow::bail!("data control device finished");
        }
        if let Some((offer, mimes)) = state.new_selection.take() {
            let clip = capture(&conn, &offer, &mimes);
            offer.destroy();
            if let Some(clip) = clip {
                if tx.send(clip).is_err() {
                    return Ok(());
                }
            }
        }
    }
}

fn capture(conn: &Connection, offer: &offer::ExtDataControlOfferV1, mimes: &[String]) -> Option<Clip> {
    if is_secret(mimes) {
        tracing::debug!("skipping secret/password clipboard entry");
        return None;
    }
    let has = |m: &str| mimes.iter().any(|x| x == m);

    if has(GNOME_COPIED_FILES) {
        if let Some(paths) = receive(conn, offer, GNOME_COPIED_FILES, MAX_BYTES, READ_TIMEOUT).and_then(|d| parse_gnome_copied_files(&d)) {
            return Some(Clip::files(&paths));
        }
    }
    if has(URI_LIST) {
        if let Some(paths) = receive(conn, offer, URI_LIST, MAX_BYTES, READ_TIMEOUT).and_then(|d| parse_uri_list(&d)) {
            return Some(Clip::files(&paths));
        }
    }

    let Some(mime) = best_text_mime(mimes) else {
        return capture_image(conn, offer, mimes);
    };
    let data = receive(conn, offer, mime, MAX_BYTES, READ_TIMEOUT)?;
    let text = String::from_utf8_lossy(&data).into_owned();
    if text.trim().is_empty() {
        None
    } else {
        Some(Clip::text(text))
    }
}

/// Only reached when no text is offered, so copying a piece of a page or a
/// spreadsheet keeps its text.
fn capture_image(conn: &Connection, offer: &offer::ExtDataControlOfferV1, mimes: &[String]) -> Option<Clip> {
    let mime = best_image_mime(mimes)?;
    let data = receive(conn, offer, mime, MAX_IMAGE_BYTES, IMAGE_READ_TIMEOUT)?;
    match read_image(mime, data) {
        Ok((label, image)) => Some(Clip::image(label, image)),
        Err(e) => {
            tracing::warn!(mime, "copied image skipped: {e:#}");
            None
        }
    }
}

/// Reads one MIME type of the offer, up to `max_bytes`. The pipe is always
/// drained or closed, never left open unread: a source such as Firefox writes
/// to it from its main thread and would freeze.
fn receive(
    conn: &Connection,
    offer: &offer::ExtDataControlOfferV1,
    mime: &str,
    max_bytes: u64,
    timeout: Duration,
) -> Option<Vec<u8>> {
    let (reader, writer) = std::io::pipe().ok()?;
    offer.receive(mime.to_string(), writer.as_fd());
    drop(writer);
    conn.flush().ok()?;

    // Read on a helper thread so a stuck source cannot block the watcher.
    let (done_tx, done_rx) = std_mpsc::channel();
    thread::spawn(move || {
        let mut buf = Vec::new();
        let res = reader.take(max_bytes + 1).read_to_end(&mut buf);
        let _ = done_tx.send(res.map(|_| buf));
    });
    match done_rx.recv_timeout(timeout) {
        Ok(Ok(buf)) if buf.len() as u64 <= max_bytes => Some(buf),
        Ok(Ok(_)) => {
            tracing::debug!(mime, "clipboard entry too large, skipped");
            None
        }
        Ok(Err(e)) => {
            tracing::warn!(mime, "clipboard read failed: {e}");
            None
        }
        Err(_) => {
            tracing::warn!(mime, "clipboard source did not answer in time");
            None
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global { name, interface, version } = event {
            if interface == wl_seat::WlSeat::interface().name && state.seat.is_none() {
                state.seat = Some(registry.bind(name, version.min(7), qh, ()));
            } else if interface == manager::ExtDataControlManagerV1::interface().name {
                state.manager = Some(registry.bind(name, 1, qh, ()));
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(_: &mut Self, _: &wl_seat::WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<manager::ExtDataControlManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &manager::ExtDataControlManagerV1,
        _: manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<device::ExtDataControlDeviceV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &device::ExtDataControlDeviceV1,
        event: device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            device::Event::DataOffer { id } => {
                state.offers.insert(id.id(), Vec::new());
            }
            device::Event::Selection { id: Some(offer) } => {
                let mimes = state.offers.remove(&offer.id()).unwrap_or_default();
                if let Some((old, _)) = state.new_selection.replace((offer, mimes)) {
                    old.destroy();
                }
            }
            device::Event::Selection { id: None } => {}
            device::Event::PrimarySelection { id: Some(offer) } => {
                state.offers.remove(&offer.id());
                offer.destroy();
            }
            device::Event::Finished => state.finished = true,
            _ => {}
        }
    }

    event_created_child!(State, device::ExtDataControlDeviceV1, [
        device::EVT_DATA_OFFER_OPCODE => (offer::ExtDataControlOfferV1, ())
    ]);
}

impl Dispatch<offer::ExtDataControlOfferV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &offer::ExtDataControlOfferV1,
        event: offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event {
            state.offers.entry(proxy.id()).or_default().push(mime_type);
        }
    }
}
