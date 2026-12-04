pub(super) mod composer;
pub(super) mod controls;
mod dates;
pub(super) mod emoji;
pub(super) mod history;
mod labels;
pub(super) mod message;
pub(super) mod overlay;
pub(super) mod sidebar;

use iced::{
    Element, Fill,
    widget::{container, image, row, rule, stack, text},
};

use crate::{app, domain::ChatSummary};

use super::theme::{appearance, metrics as m, typography as ty};

pub(super) fn chat_header<'a>(
    state: &'a app::State,
    chat: Option<&'a ChatSummary>,
    inset: f32,
) -> Element<'a, app::Message> {
    let title = chat.map_or("", chat_title);
    let title = row![]
        .extend(chat.map(|chat| sized_avatar(state, chat, 32)))
        .push(labels::line(
            title,
            ty::HEADING_FONT,
            ty::CHAT_TITLE,
            21.0,
            false,
        ))
        .align_y(iced::Alignment::Center)
        .spacing(m::GAP)
        .width(Fill);
    let title: Element<'_, app::Message> =
        if let Some(chat) = chat.filter(|chat| chat.kind == crate::domain::ChatKind::Private) {
            controls::focus_button(
                iced::widget::button(title)
                    .width(Fill)
                    .padding(0)
                    .style(appearance::toolbar_action),
                Some(app::Message::OpenPeerPanel(chat.id)),
                None,
            )
        } else {
            title.into()
        };
    let search = chat.map(|_| {
        controls::icon_button(
            controls::Icon::Search,
            "Search this chat (Ctrl+F)",
            36,
            Some(app::Message::SearchInOpenChat),
            appearance::toolbar_action,
        )
    });
    let header = container(row![title].extend(search).align_y(iced::Alignment::Center))
        .width(Fill)
        .center_y(m::HEADER_HEIGHT)
        .style(appearance::surface)
        .padding(iced::Padding::ZERO.left(inset).right(inset))
        .into();
    surface_edge(header, false)
}

pub(super) fn surface_edge(
    content: Element<'_, app::Message>,
    top: bool,
) -> Element<'_, app::Message> {
    stack![
        content,
        container(rule::horizontal(1).style(appearance::divider))
            .width(Fill)
            .height(Fill)
            .align_y(if top {
                iced::alignment::Vertical::Top
            } else {
                iced::alignment::Vertical::Bottom
            }),
    ]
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
