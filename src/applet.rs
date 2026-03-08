use cosmic::applet::{menu_button, padded_control};
use cosmic::cosmic_theme::Spacing;
use cosmic::iced::futures::StreamExt;
use cosmic::iced::platform_specific::shell::commands::popup::{destroy_popup, get_popup};
use cosmic::iced::widget::{column, row, scrollable};
use cosmic::iced::{self, Alignment, Length, Subscription, window};
use cosmic::widget::{button, container, divider, icon, search_input, text};
use cosmic::{app, Element, Task};

use crate::clipboard;
use crate::paste;
use crate::storage::{HistoryEntry, SharedStorage};

pub struct ClipboardApplet {
    core: cosmic::app::Core,
    popup: Option<window::Id>,
    entries: Vec<HistoryEntry>,
    search_query: String,
    storage: SharedStorage,
}

#[derive(Debug, Clone)]
pub enum Message {
    TogglePopup,
    CloseRequested(window::Id),
    ClipboardEvent(String),
    SearchChanged(String),
    SelectEntry(i64),
    DeleteEntry(i64),
    ClearAll,
    PasteResult(Result<(), String>),
}

impl cosmic::Application for ClipboardApplet {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = SharedStorage;
    type Message = Message;
    const APP_ID: &'static str = "dev.crates.CosmicClipboard";

    fn init(core: cosmic::app::Core, storage: Self::Flags) -> (Self, app::Task<Message>) {
        tracing::info!(pid = std::process::id(), "applet init");
        let entries = storage
            .lock()
            .ok()
            .and_then(|s| s.list().ok())
            .unwrap_or_default();

        (
            Self {
                core,
                popup: None,
                entries,
                search_query: String::new(),
                storage,
            },
            Task::none(),
        )
    }

    fn core(&self) -> &cosmic::app::Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut cosmic::app::Core {
        &mut self.core
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }

    fn update(&mut self, message: Message) -> app::Task<Message> {
        match message {
            Message::TogglePopup => {
                tracing::info!(pid = std::process::id(), "toggle requested (panel click)");
                return self.toggle_popup();
            }

            Message::CloseRequested(id) => {
                tracing::info!(window_id = ?id, current_popup = ?self.popup, "close requested");
                if Some(id) == self.popup {
                    self.popup = None;
                    return destroy_popup(id);
                }
            }

            Message::ClipboardEvent(text) => {
                if let Ok(storage) = self.storage.lock() {
                    if let Err(e) = storage.insert(&text) {
                        tracing::error!("storage insert error: {e}");
                    }
                }
                if self.popup.is_some() {
                    self.refresh_entries();
                }
            }

            Message::SearchChanged(query) => {
                self.search_query = query;
                self.refresh_entries();
            }

            Message::SelectEntry(id) => {
                let content = self
                    .entries
                    .iter()
                    .find(|e| e.id == id)
                    .map(|e| e.content.clone());

                tracing::info!(
                    entry_id = id,
                    has_content = content.is_some(),
                    content_len = content.as_ref().map(|c| c.len()),
                    "SelectEntry"
                );

                let close_task = if let Some(p) = self.popup.take() {
                    destroy_popup(p)
                } else {
                    return Task::none();
                };

                if let Some(ref content) = content {
                    match paste::set_clipboard_text(content) {
                        Ok(()) => tracing::info!("clipboard set ok"),
                        Err(e) => tracing::warn!("set clipboard failed: {e}"),
                    }
                }
                if content.is_some() {
                    tokio::spawn(async move {
                        if let Err(e) = paste::simulate_paste_key().await {
                            tracing::warn!("paste key failed: {e}");
                        } else {
                            tracing::info!("paste key sent");
                        }
                    });
                }
                return close_task;
            }

            Message::DeleteEntry(id) => {
                if let Ok(storage) = self.storage.lock() {
                    if let Err(e) = storage.delete(id) {
                        tracing::error!("storage delete error: {e}");
                    }
                }
                self.refresh_entries();
            }

            Message::ClearAll => {
                if let Ok(storage) = self.storage.lock() {
                    if let Err(e) = storage.clear_all() {
                        tracing::error!("storage clear error: {e}");
                    }
                }
                self.refresh_entries();
            }

            Message::PasteResult(Err(msg)) => {
                tracing::warn!("paste fallback: {msg}");
            }

            Message::PasteResult(Ok(())) => {}
        }

        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::run(|| clipboard::clipboard_stream().map(Message::ClipboardEvent))
    }

    fn view(&self) -> Element<'_, Message> {
        self.core
            .applet
            .icon_button("edit-paste-symbolic")
            .on_press_down(Message::TogglePopup)
            .into()
    }

    fn view_window(&self, id: window::Id) -> Element<'_, Message> {
        if self.popup != Some(id) {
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
            .map(|entry| {
                let display = truncate_text(&entry.content, 80);
                let eid = entry.id;

                let content_row = row![
                    text::body(display),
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

                menu_button(content_row)
                    .on_press(Message::SelectEntry(eid))
                    .into()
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

        self.core
            .applet
            .popup_container(container(content))
            .max_height(500.)
            .max_width(450.)
            .into()
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        Some(Message::CloseRequested(id))
    }
}

impl ClipboardApplet {
    fn toggle_popup(&mut self) -> app::Task<Message> {
        if let Some(p) = self.popup.take() {
            tracing::info!(pid = std::process::id(), popup_id = ?p, "popup closing");
            return destroy_popup(p);
        }
        self.open_popup()
    }

    fn open_popup(&mut self) -> app::Task<Message> {
        self.search_query.clear();
        self.refresh_entries();

        let new_id = window::Id::unique();
        self.popup.replace(new_id);
        tracing::info!(pid = std::process::id(), popup_id = ?new_id, "popup opening");

        let main_id = match self.core.main_window_id() {
            Some(id) => id,
            None => return Task::none(),
        };
        let popup_settings = self.core.applet.get_popup_settings(
            main_id,
            new_id,
            None,
            None,
            None,
        );

        get_popup(popup_settings)
    }

    fn refresh_entries(&mut self) {
        if let Ok(storage) = self.storage.lock() {
            self.entries = if self.search_query.is_empty() {
                storage.list().unwrap_or_default()
            } else {
                storage.search(&self.search_query).unwrap_or_default()
            };
        }
    }
}

fn truncate_text(s: &str, max_chars: usize) -> String {
    let first_line = s.lines().next().unwrap_or(s);
    let multiline = s.contains('\n');
    if first_line.chars().count() > max_chars {
        let truncated: String = first_line.chars().take(max_chars).collect();
        format!("{truncated}...")
    } else if multiline {
        format!("{first_line}...")
    } else {
        first_line.to_string()
    }
}
