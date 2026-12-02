pub(super) mod composer;
pub(super) mod controls;
mod dates;
pub(super) mod emoji;
pub(super) mod history;
pub(super) mod message;
pub(super) mod overlay;
pub(super) mod sidebar;

use iced::{
    Element, Fill,
    widget::{container, image, row, text},
};

use crate::{app, domain::ChatSummary};

use super::theme::{appearance, metrics as m, typography as ty};

pub(super) fn chat_header<'a>(
    state: &app::State,
    chat: Option<&'a ChatSummary>,
    inset: f32,
) -> Element<'a, app::Message> {
    let title = chat.map_or("", chat_title);
    let title = row![]
        .extend(chat.map(|chat| sized_avatar(state, chat, 32)))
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
    let search = chat.map(|_| {
        controls::icon_button(
            controls::Icon::Search,
            "Search this chat (Ctrl+F)",
            36,
            Some(app::Message::SearchInOpenChat),
            appearance::toolbar_action,
        )
    });
    container(row![title].extend(search).align_y(iced::Alignment::Center))
        .width(Fill)
        .center_y(m::HEADER_HEIGHT)
        .style(|theme| appearance::surface_edge(theme, false))
        .padding(iced::Padding::ZERO.left(inset).right(inset))
        .into()
}

fn chat_avatar<'a>(state: &app::State, chat: &ChatSummary) -> Element<'a, app::Message> {
    sized_avatar(state, chat, m::AVATAR_SIZE)
}

fn sized_avatar<'a>(
    state: &app::State,
    chat: &ChatSummary,
    size: u32,
) -> Element<'a, app::Message> {
    if chat.is_saved_messages {
        return container(text("▣").font(ty::HEADING_FONT))
            .center(size)
            .style(appearance::badge)
            .into();
    }
    if let Some(handle) = state.chat_avatar(chat) {
        return image(handle.clone()).width(size).height(size).into();
    }
    let initial = chat
        .title
        .chars()
        .find(|character| !character.is_whitespace())
        .unwrap_or('?')
        .to_uppercase()
        .to_string();
    container(text(initial).font(ty::HEADING_FONT))
        .center(size)
        .style({
            let id = chat.id;
            move |theme| appearance::avatar(theme, id, size)
        })
        .into()
}

fn chat_title(chat: &ChatSummary) -> &str {
    if chat.is_saved_messages {
        "Saved Messages"
    } else {
        &chat.title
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
