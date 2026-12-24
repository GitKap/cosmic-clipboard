use cosmic::applet::{menu_button, padded_control};
use cosmic::cosmic_theme::Spacing;
use cosmic::iced::platform_specific::runtime::wayland::layer_surface::SctkLayerSurfaceSettings;
use cosmic::iced::platform_specific::shell::commands::layer_surface::{
    destroy_layer_surface, get_layer_surface, Anchor, KeyboardInteractivity, Layer,
};
use cosmic::iced::widget::{column, row, scrollable};
use cosmic::iced::{self, Alignment, Length, Subscription, window};
use cosmic::widget::{button, container, divider, icon, search_input, text};
use cosmic::{app, Element, Task};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::thread;
use std::time::Duration;
use tokio::sync::mpsc;

use crate::entry_view::entry_label;
use crate::paste;
use crate::storage::{HistoryEntry, SharedStorage};

fn socket_path() -> String {
    let dir = std::env::var("HOME")
        .ok()
        .map(|h| std::path::PathBuf::from(h).join(".local/state/cosmic-clipboard"))
        .or_else(|| {
            dirs::state_dir()
                .or_else(dirs::data_local_dir)
                .map(|d| d.join("cosmic-clipboard"))
        })
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
    dir.join("cosmic-clipboard-overlay.sock")
        .display()
        .to_string()
}

static SOCKET_RELEASED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Remove our socket path once. After release, a newer overlay may own the
/// path, so it must not be removed again.
fn release_socket() {
    if !SOCKET_RELEASED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        let _ = std::fs::remove_file(socket_path());
    }
}

/// If an overlay is already running, signal it to close and return `true`.
pub fn try_close_existing() -> bool {
    let path = socket_path();
    if let Ok(mut stream) = UnixStream::connect(&path) {
        let _ = stream.write_all(b"c");
        true
    } else {
        false
    }
}

/// Run the overlay as a standalone COSMIC application with a layer surface.
pub fn run(storage: SharedStorage) -> cosmic::iced::Result {
    let settings = cosmic::app::Settings::default()
        .no_main_window(true)
        .exit_on_close(true)
        .transparent(true)
        .size(cosmic::iced::Size::new(450.0, 500.0));

    let result = cosmic::app::run::<ClipboardOverlay>(settings, storage);
    release_socket();
    result
}

struct ClipboardOverlay {
    core: cosmic::app::Core,
    surface_id: Option<window::Id>,
    entries: Vec<HistoryEntry>,
    search_query: String,
    storage: SharedStorage,
    selected: usize,
}

#[derive(Debug, Clone)]
enum Message {
    Close,
    ExternalClose,
    CloseRequested(window::Id),
    SearchChanged(String),
    KeyChar(String),
    KeyBackspace,
    SelectEntry(i64),
    AcceptSelected,
    MoveUp,
    MoveDown,
    DeleteEntry(i64),
    ClearAll,
    PasteFinished,
}

impl cosmic::Application for ClipboardOverlay {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = SharedStorage;
    type Message = Message;
    const APP_ID: &'static str = "dev.crates.CosmicClipboardOverlay";

    fn init(core: cosmic::app::Core, storage: Self::Flags) -> (Self, app::Task<Message>) {
        tracing::info!(pid = std::process::id(), "overlay init");
        let entries = storage
            .lock()
            .ok()
            .and_then(|s| s.list().ok())
            .unwrap_or_default();

        let surface_id = window::Id::unique();
        let app = Self {
            core,
            surface_id: Some(surface_id),
            entries,
            search_query: String::new(),
            storage,
            selected: 0,
        };

        let layer_task = get_layer_surface(SctkLayerSurfaceSettings {
            id: surface_id,
            layer: Layer::Overlay,
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
            anchor: Anchor::TOP,
            namespace: "cosmic-clipboard-overlay".to_string(),
            size: Some((Some(450), Some(500))),
            ..Default::default()
        });
        tracing::info!(overlay_id = ?surface_id, "overlay layer surface requested");

        (app, layer_task)
    }

    fn core(&self) -> &cosmic::app::Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut cosmic::app::Core {
        &mut self.core
    }

    fn update(&mut self, message: Message) -> app::Task<Message> {
        match message {
            Message::Close | Message::ExternalClose => {
                tracing::info!("overlay closing");
                return self.close();
            }

            Message::CloseRequested(id) => {
                if Some(id) == self.surface_id {
                    self.surface_id = None;
                    return cosmic::iced::exit();
                }
            }

            Message::SearchChanged(query) => {
                self.search_query = query;
                self.refresh_entries();
                self.selected = 0;
            }

            Message::KeyChar(c) => {
                self.search_query.push_str(&c);
                self.refresh_entries();
                self.selected = 0;
            }

            Message::KeyBackspace => {
                self.search_query.pop();
                self.refresh_entries();
                self.selected = 0;
            }

            Message::MoveDown => {
                if !self.entries.is_empty() {
                    self.selected = (self.selected + 1).min(self.entries.len() - 1);
                }
            }

            Message::MoveUp => {
                self.selected = self.selected.saturating_sub(1);
            }

            Message::AcceptSelected => {
                if let Some(entry) = self.entries.get(self.selected) {
                    let id = entry.id;
                    return self.update(Message::SelectEntry(id));
                }
            }

            Message::SelectEntry(id) => {
                let content = self.storage.lock().ok().and_then(|s| {
                    s.clip(id)
                        .inspect_err(|e| tracing::error!("storage read error: {e}"))
                        .ok()
                        .flatten()
                });

                // Fires when someone else takes the clipboard. This process must
                // keep serving until then: on Wayland the clipboard empties when
                // its owner exits.
                let mut served = None;
                if let Some(ref content) = content {
                    match paste::set_clipboard(content) {
                        Ok(done) => {
                            tracing::info!(kind = ?content.kind, "clipboard set ok");
                            served = Some(done);
                        }
                        Err(e) => tracing::warn!("set clipboard failed: {e}"),
                    }
                }
                // Let the next Super+V open a fresh overlay instead of closing
                // this one, which only lingers to serve the clipboard.
                release_socket();

                let hide_task = if let Some(sid) = self.surface_id.take() {
                    destroy_layer_surface(sid)
                } else {
                    Task::none()
                };

                if let Some(kind) = content.as_ref().map(|c| c.kind) {
                    let paste_task = Task::perform(
                        async move {
                            if let Err(e) = paste::simulate_paste_key(kind).await {
                                tracing::warn!("paste key failed: {e}");
                            }
                            if let Some(done) = served {
                                tracing::info!("serving clipboard until it is replaced");
                                let _ = done.await;
                            }
                        },
                        |()| Message::PasteFinished,
                    )
                    .map(cosmic::Action::App);
                    return Task::batch([hide_task, paste_task]);
                }
                return Task::batch([hide_task, cosmic::iced::exit()]);
            }

            Message::PasteFinished => {
                tracing::info!("clipboard replaced, exiting overlay");
                return cosmic::iced::exit();
            }

            Message::DeleteEntry(id) => {
                if let Ok(storage) = self.storage.lock() {
                    let _ = storage.delete(id);
                }
                self.refresh_entries();
            }

            Message::ClearAll => {
                if let Ok(storage) = self.storage.lock() {
                    let _ = storage.clear_all();
                }
                self.refresh_entries();
            }
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            cosmic::iced::event::listen_with(filter_keys),
            Subscription::run(close_signal_stream),
        ])
    }

    fn view(&self) -> Element<'_, Message> {
        cosmic::widget::text("").into()
    }

    fn view_window(&self, id: window::Id) -> Element<'_, Message> {
        if self.surface_id != Some(id) {
            return cosmic::widget::text("").into();
        }

        let Spacing {
            space_xxs, space_s, ..
        } = cosmic::theme::active().cosmic().spacing;

        let search = padded_control(
            search_input("Search clipboard history...", &self.search_query)
                .on_input(Message::SearchChanged),
        );

        let entries_list: Vec<Element<'_, Message>> = self
            .entries
            .iter()
            .enumerate()
            .map(|(idx, entry)| {
                let eid = entry.id;
                let is_selected = idx == self.selected;

                let content_row = row![
                    entry_label(entry),
                    cosmic::widget::Space::new().width(Length::Fill),
                    button::icon(
                        icon::from_name("edit-delete-symbolic")
                            .size(16)
                            .symbolic(true),
                    )
                    .extra_small()
                    .on_press(Message::DeleteEntry(eid)),
                ]
                .align_y(Alignment::Center)
                .spacing(space_xxs);

                let btn: Element<'_, Message> = menu_button(content_row)
                    .on_press(Message::SelectEntry(eid))
                    .into();

                if is_selected {
                    container(btn)
                        .class(cosmic::style::iced::Container::custom(|theme| {
                            let cosmic = theme.cosmic();
                            cosmic::iced::widget::container::Style {
                                background: Some(
                                    cosmic::iced::Color::from(
                                        cosmic.accent.base,
                                    )
                                    .into(),
                                ),
                                text_color: Some(cosmic.accent.on.into()),
                                icon_color: Some(cosmic.accent.on.into()),
                                ..Default::default()
                            }
                        }))
                        .width(Length::Fill)
                        .into()
                } else {
                    btn
                }
            })
            .collect();

        let entries_column = if entries_list.is_empty() {
            column![padded_control(
                container(text::body("No clipboard history")).center_x(Length::Fill)
            )]
        } else {
            iced::widget::Column::with_children(entries_list)
        };

        let clear_btn = menu_button(text::body("Clear all")).on_press(Message::ClearAll);

        let content = column![
            search,
            padded_control(divider::horizontal::default()).padding([space_xxs, space_s]),
            scrollable(entries_column).height(Length::Fill),
            padded_control(divider::horizontal::default()).padding([space_xxs, space_s]),
            clear_btn,
        ]
        .align_x(Alignment::Start)
        .padding([8, 0]);

        container(content)
            .class(cosmic::style::iced::Container::custom(|theme| {
                let cosmic = theme.cosmic();
                let corners = cosmic.corner_radii;
                cosmic::iced::widget::container::Style {
                    text_color: Some(cosmic.background(false).on.into()),
                    background: Some(
                        cosmic::iced::Color::from(cosmic.background(false).base).into(),
                    ),
                    border: cosmic::iced::Border {
                        radius: corners.radius_m.into(),
                        width: 1.0,
                        color: cosmic.background(false).divider.into(),
                    },
                    shadow: cosmic::iced::Shadow::default(),
                    icon_color: Some(cosmic.background(false).on.into()),
                    snap: true,
                }
            }))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        Some(Message::CloseRequested(id))
    }
}

impl ClipboardOverlay {
    fn close(&mut self) -> app::Task<Message> {
        if let Some(id) = self.surface_id.take() {
            return Task::batch([destroy_layer_surface(id), cosmic::iced::exit()]);
        }
        cosmic::iced::exit()
    }

    fn refresh_entries(&mut self) {
        if let Ok(storage) = self.storage.lock() {
            self.entries = if self.search_query.is_empty() {
                storage.list().unwrap_or_default()
            } else {
                storage.search(&self.search_query).unwrap_or_default()
            };
        }
        if !self.entries.is_empty() {
            self.selected = self.selected.min(self.entries.len() - 1);
        } else {
            self.selected = 0;
        }
    }
}

fn filter_keys(
    event: cosmic::iced::Event,
    _status: cosmic::iced::event::Status,
    _window: window::Id,
) -> Option<Message> {
    use cosmic::iced::keyboard::key::Named;
    use cosmic::iced::keyboard::{Event as KbEvent, Key};
    if let cosmic::iced::Event::Keyboard(KbEvent::KeyPressed { key, .. }) = event {
        match key {
            Key::Named(Named::Escape) => Some(Message::Close),
            Key::Named(Named::ArrowDown) => Some(Message::MoveDown),
            Key::Named(Named::ArrowUp) => Some(Message::MoveUp),
            Key::Named(Named::Enter) => Some(Message::AcceptSelected),
            Key::Named(Named::Backspace) => Some(Message::KeyBackspace),
            Key::Character(c) => {
                let s = c.as_str();
                if s.chars().all(|ch| !ch.is_control()) {
                    Some(Message::KeyChar(s.to_owned()))
                } else {
                    None
                }
            }
            _ => None,
        }
    } else {
        None
    }
}

/// Listens on a Unix socket for close signals from subsequent `--toggle` invocations.
fn close_signal_stream() -> impl cosmic::iced::futures::Stream<Item = Message> + Send {
    let (tx, rx) = mpsc::unbounded_channel();

    thread::Builder::new()
        .name("overlay-socket".into())
        .spawn(move || {
            let path = socket_path();
            if let Some(parent) = std::path::Path::new(&path).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::remove_file(&path);
            let listener = match UnixListener::bind(&path) {
                Ok(l) => l,
                Err(e) => {
                    tracing::error!("overlay socket bind failed: {e}");
                    return;
                }
            };
            tracing::info!(path = %path, "overlay socket listening");

            for stream_result in listener.incoming() {
                if tx.is_closed() {
                    break;
                }
                if let Ok(mut stream) = stream_result {
                    stream
                        .set_read_timeout(Some(Duration::from_millis(200)))
                        .ok();
                    let mut buf = [0u8; 1];
                    if stream.read_exact(&mut buf).is_ok() && buf[0] == b'c' {
                        let _ = tx.send(Message::ExternalClose);
                        break;
                    }
                }
            }
            let _ = std::fs::remove_file(&path);
        })
        .expect("failed to spawn overlay socket thread");

    cosmic::iced::futures::stream::unfold(rx, |mut rx| async move {
        let msg = rx.recv().await?;
        Some((msg, rx))
    })
}
