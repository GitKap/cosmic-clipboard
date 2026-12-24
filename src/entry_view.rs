//! How one history entry looks in the lists of the applet and the overlay.

use cosmic::iced::widget::{image, row};
use cosmic::iced::{Alignment, ContentFit, Length};
use cosmic::widget::{container, text};
use cosmic::Element;

use crate::storage::HistoryEntry;

const THUMB_WIDTH: f32 = 96.0;
const THUMB_HEIGHT: f32 = 48.0;

pub fn entry_label<'a, M: 'a>(entry: &HistoryEntry) -> Element<'a, M> {
    let label = text::body(entry.label(80));
    let Some(handle) = &entry.thumb else {
        return label.into();
    };
    let picture = image(handle.clone())
        .content_fit(ContentFit::ScaleDown)
        .width(Length::Fixed(THUMB_WIDTH))
        .height(Length::Fixed(THUMB_HEIGHT));
    row![container(picture), label]
        .align_y(Alignment::Center)
        .spacing(12)
        .into()
}
