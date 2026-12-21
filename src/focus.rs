//! Find the app id of the focused (activated) window, via COSMIC's
//! toplevel-info protocol on top of ext-foreign-toplevel-list.
//!
//! Used to pick the right paste shortcut: terminals take Ctrl+Shift+V, and a
//! plain Ctrl+V there reaches the shell as a literal character instead.

use cosmic_protocols::toplevel_info::v1::client::{
    zcosmic_toplevel_handle_v1::{self, ZcosmicToplevelHandleV1},
    zcosmic_toplevel_info_v1::{self, ZcosmicToplevelInfoV1},
};
use wayland_client::{
    event_created_child,
    protocol::wl_registry::{self, WlRegistry},
    Connection, Dispatch, Proxy, QueueHandle,
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
    ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};

const STATE_ACTIVATED: u32 = 2;

#[derive(Default)]
struct Toplevel {
    ext: Option<ExtForeignToplevelHandleV1>,
    app_id: String,
    activated: bool,
    /// COSMIC sent this window's state.
    has_state: bool,
}

#[derive(Default)]
struct State {
    list: Option<ExtForeignToplevelListV1>,
    info: Option<ZcosmicToplevelInfoV1>,
    toplevels: Vec<Toplevel>,
    /// Set by toplevel-info `done`: every requested state has been sent.
    info_done: bool,
}

/// App id of the activated window, or None if it cannot be told.
pub fn active_app_id() -> Option<String> {
    match query() {
        Ok(id) => id,
        Err(e) => {
            tracing::debug!("active window query failed: {e}");
            None
        }
    }
}

fn query() -> anyhow::Result<Option<String>> {
    let conn = Connection::connect_to_env()?;
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());

    let mut state = State::default();
    // Globals, then the toplevel list with each window's app_id.
    queue.roundtrip(&mut state)?;
    let (Some(_list), Some(info)) = (state.list.clone(), state.info.clone()) else {
        anyhow::bail!("compositor lacks ext-foreign-toplevel-list or cosmic toplevel-info v2");
    };
    queue.roundtrip(&mut state)?;

    // Ask COSMIC for each window's state (activated, ...).
    for (i, t) in state.toplevels.iter().enumerate() {
        if let Some(ext) = &t.ext {
            info.get_cosmic_toplevel(ext, &qh, i);
        }
    }
    // cosmic-comp sends the states on its next refresh and ends the batch
    // with `done`, not within the roundtrip itself, so wait for it.
    state.info_done = false;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(300);
    let complete = |s: &State| s.info_done || s.toplevels.iter().all(|t| t.has_state);
    while !complete(&state) && std::time::Instant::now() < deadline {
        queue.roundtrip(&mut state)?;
        if !complete(&state) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    Ok(state
        .toplevels
        .iter()
        .find(|t| t.activated)
        .map(|t| t.app_id.clone()))
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global { name, interface, version } = event {
            if interface == ExtForeignToplevelListV1::interface().name {
                state.list = Some(registry.bind(name, version.min(1), qh, ()));
            } else if interface == ZcosmicToplevelInfoV1::interface().name && version >= 2 {
                state.info = Some(registry.bind(name, version.min(3), qh, ()));
            }
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            state.toplevels.push(Toplevel { ext: Some(toplevel), ..Default::default() });
        }
    }

    event_created_child!(State, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_handle_v1::Event::AppId { app_id } = event {
            if let Some(t) = state.toplevels.iter_mut().find(|t| t.ext.as_ref() == Some(handle)) {
                t.app_id = app_id;
            }
        }
    }
}

impl Dispatch<ZcosmicToplevelInfoV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZcosmicToplevelInfoV1,
        event: zcosmic_toplevel_info_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zcosmic_toplevel_info_v1::Event::Done = event {
            state.info_done = true;
        }
    }
}

impl Dispatch<ZcosmicToplevelHandleV1, usize> for State {
    fn event(
        state: &mut Self,
        _: &ZcosmicToplevelHandleV1,
        event: zcosmic_toplevel_handle_v1::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zcosmic_toplevel_handle_v1::Event::State { state: raw } = event {
            let activated = raw
                .chunks_exact(4)
                .any(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]]) == STATE_ACTIVATED);
            if let Some(t) = state.toplevels.get_mut(*index) {
                t.activated = activated;
                t.has_state = true;
            }
        }
    }
}

/// Terminals paste with Ctrl+Shift+V. Matched on the app id, case ignored.
pub fn is_terminal(app_id: &str) -> bool {
    const TERMINALS: &[&str] = &[
        "com.system76.cosmicterm",
        "org.gnome.terminal",
        "org.gnome.console",
        "org.gnome.ptyxis",
        "org.kde.konsole",
        "kitty",
        "alacritty",
        "foot",
        "footclient",
        "org.wezfurlong.wezterm",
        "com.mitchellh.ghostty",
        "xterm",
        "terminator",
        "tilix",
        "com.gexperts.tilix",
        "xfce4-terminal",
    ];
    let id = app_id.to_ascii_lowercase();
    TERMINALS.contains(&id.as_str()) || id.ends_with("terminal") || id.ends_with("term")
}
