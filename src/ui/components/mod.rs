pub(super) mod composer;
pub(super) mod history;
pub(super) mod message;
pub(super) mod overlay;
pub(super) mod sidebar;

use iced::{
    Element, Fill,
    widget::{button, container, image, row, text},
};

use crate::{app, domain::ChatSummary};

use super::theme::{appearance, metrics as m, typography as ty};

pub(super) fn chat_header<'a>(
    state: &app::State,
    chat: Option<&'a ChatSummary>,
) -> Element<'a, app::Message> {
    let title = chat.map_or("", |chat| chat.title.as_str());
    let logout_pending = state.logout_pending();
    let title = row![]
        .extend(chat.map(|chat| chat_avatar(state, chat)))
        .push(
            container(
                text(title)
                    .size(ty::CHAT_TITLE)
                    .font(ty::HEADING_FONT)
                    .wrapping(text::Wrapping::None),
            )
            .width(Fill)
            .clip(true),
        )
        .align_y(iced::Alignment::Center)
        .spacing(m::GAP)
        .width(Fill);
    container(
        row![
            title,
            super::theme_button(state.color_scheme()),
            button(if logout_pending {
                "Logging out…"
            } else {
                "Log out"
            })
            .style(appearance::toolbar_action)
            .padding(m::ACTION_PADDING)
            .on_press_maybe((!logout_pending).then_some(app::Message::LogOut)),
        ]
        .align_y(iced::Alignment::Center)
        .spacing(m::GAP),
    )
    .width(Fill)
    .height(m::HEADER_HEIGHT)
    .style(appearance::surface)
    .align_y(iced::Alignment::Center)
    .padding([0, m::CONVERSATION_PADDING])
    .into()
}

fn chat_avatar<'a>(state: &app::State, chat: &ChatSummary) -> Element<'a, app::Message> {
    if let Some(handle) = state.chat_avatar(chat) {
        return image(handle.clone())
            .width(m::AVATAR_SIZE)
            .height(m::AVATAR_SIZE)
            .into();
    }
    let initial = chat
        .title
        .chars()
        .find(|character| !character.is_whitespace())
        .unwrap_or('?')
        .to_uppercase()
        .to_string();
    container(text(initial).font(ty::HEADING_FONT))
        .center(m::AVATAR_SIZE)
        .style(appearance::avatar)
        .into()
}

fn time_label(unix_seconds: Option<i32>, prefix: &str, suffix: &str) -> String {
    if let Some(seconds) = unix_seconds {
        // TDLib supplies Unix seconds. Both surfaces use UTC.
        let minutes = seconds / 60;
        format!(
            "{prefix}{:02}:{:02}{suffix}",
            minutes / 60 % 24,
            minutes % 60
        )
    } else {
        format!("{} {}", prefix.trim_end(), suffix.trim_start())
            .trim()
            .to_owned()
    }
}

fn delivery_mark(message_id: i64, read_through: Option<i64>) -> Option<&'static str> {
    let read_through = read_through?;
    (message_id > 0).then_some(if message_id <= read_through {
        "✓✓"
    } else {
        "✓"
    })
}
