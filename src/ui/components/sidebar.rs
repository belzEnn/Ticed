use std::borrow::Cow;

use super::{
    chat_avatar, chat_title,
    controls::{Icon, focus_button, icon_button},
    dates, delivery_mark, labels,
};

use crate::ui::theme::{appearance, metrics as m, typography as ty};
use crate::{
    app,
    domain::{AVATAR_VISIBLE_LIMIT, ChatSummary, ConnectionState, SearchScope},
};
use iced::{
    Element, Event, Fill, Length, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, overlay, renderer,
        widget::{Id, Operation, Tree, operation, tree},
    },
    mouse,
    widget::{
        button, column, container, mouse_area, row, scrollable, space, text, text_input, tooltip,
    },
    window,
};

pub(in crate::ui) fn view(state: &app::State, width: f32) -> Element<'_, app::Message> {
    let forwarding = state.forward_selection().is_some();
    if let Some(search) = state.search() {
        return container(search_view(search))
            .style(appearance::surface)
            .width(width)
            .height(Fill)
            .into();
    }
    let mut chats = column![].padding(m::SIDEBAR_INSET);
    for chat in state.chats() {
        chats = chats.push(chat_row(state, chat, forwarding));
    }
    if let Some(error) = state.chat_action_error() {
        chats = chats.push(text(error).style(appearance::error_text));
    }
    if let Some(error) = state.chat_page_error() {
        chats = chats
            .push(text(error).style(appearance::error_text))
            .push(button("Retry").on_press(app::Message::RetryChatPage));
    } else if state.chat_page_loading() {
        chats = chats.push(text("Loading chats…").style(appearance::muted_text));
    }
    let list = scrollable(chats)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new().width(10).scroller_width(4),
        ))
        .style(appearance::scrollbar)
        .height(Length::Fill)
        .id(app::CHAT_LIST_SCROLL_ID)
        .on_scroll(|viewport| {
            let offset_y = viewport.absolute_offset().y;
            let viewport_height = viewport.bounds().height;
            let remaining_y = viewport.content_bounds().height - viewport_height - offset_y;
            let row_height = m::CHAT_ROW_HEIGHT as f32;
            let first = ((offset_y - f32::from(m::SIDEBAR_INSET)).max(0.0) / row_height) as usize;
            app::Message::ChatsScrolled(app::ChatListViewport {
                anchor: state.chats().get(first).map(|chat| chat.id),
                inset: offset_y - first as f32 * row_height,
                row_height,
                near_start: offset_y <= viewport_height,
                near_end: offset_y > 0.0 && remaining_y <= viewport_height,
            })
        });
    let viewport = Element::new(AvatarViewport {
        list: list.into(),
        chats: state.chats(),
        open_avatar: state
            .open_chat_id()
            .and_then(|id| state.chat(id))
            .and_then(|chat| chat.avatar_file_id),
    });
    let notice = match state.connection_state() {
        Some(ConnectionState::Offline) => Some("Waiting for network…"),
        Some(ConnectionState::Connecting) => Some("Connecting to Telegram…"),
        Some(ConnectionState::Updating) => Some("Updating messages…"),
        Some(ConnectionState::Online) | None => None,
    };
    let mut content = column![].height(Fill);
    if forwarding {
        content = content.push(
            container(text("Choose a chat to forward to").size(ty::PREVIEW))
                .padding([0, 12])
                .center_y(m::HEADER_HEIGHT),
        );
    } else {
        content = content.push(search_bar(None));
    }
    if !forwarding || state.folders().len() > 1 {
        let folders = state
            .folders()
            .iter()
            .map(|folder| (folder.list, folder.title.as_ref()));
        let fallback = state
            .folders()
            .is_empty()
            .then_some((crate::domain::ChatList::Main, "All chats"));
        let archive = (!forwarding).then_some((crate::domain::ChatList::Archive, "Archive"));
        let tabs = row(fallback
            .into_iter()
            .chain(folders)
            .chain(archive)
            .map(|(list, title)| {
                let selected = state.chat_list() == list;
                button(text(title).wrapping(text::Wrapping::None))
                    .style(move |theme, status| appearance::chat_button(theme, status, selected))
                    .on_press(app::Message::SelectChatList(list))
                    .into()
            }))
        .spacing(m::GAP_TINY)
        .padding(m::SIDEBAR_INSET);
        content = content.push(
            scrollable(tabs)
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new(),
                ))
                .width(Fill),
        );
    }
    content = content.push(viewport);
    if let Some(notice) = notice {
        content = content.push(
            container(text(notice))
                .center_x(Fill)
                .padding(m::SIDEBAR_INSET),
        );
    }
    container(content)
        .style(appearance::surface)
        .width(width)
        .height(Fill)
        .into()
}

fn search_bar(search: Option<&app::Search>) -> Element<'_, app::Message> {
    let placeholder = match search.map(|search| search.scope) {
        Some(SearchScope::Chat(_)) => "Search this chat",
        _ => "Search chats (Ctrl+K)",
    };
    let submit = match search {
        Some(search) if !search.loading() && !search.query.trim().is_empty() => {
            Some(app::Message::SubmitSearch)
        }
        None => Some(app::Message::OpenSearch(SearchScope::Global)),
        _ => None,
    };
    let menu = icon_button(
        Icon::Menu,
        "Application menu",
        36,
        Some(app::Message::ToggleAccountMenu),
        appearance::toolbar_action,
    );
    let input = text_input(placeholder, search.map_or("", |search| &search.query))
        .id("sidebar-search")
        .size(ty::PREVIEW)
        .padding([9, 8])
        .style(appearance::search)
        .on_input(app::Message::SearchChanged)
        .on_submit_maybe(submit.clone());
    let mut controls = row![menu, input]
        .spacing(4)
        .align_y(iced::Alignment::Center);
    if search.is_some() {
        controls = controls
            .push(icon_button(
                Icon::Search,
                "Search (Enter)",
                36,
                submit,
                appearance::toolbar_action,
            ))
            .push(icon_button(
                Icon::Close,
                "Close search (Esc)",
                36,
                Some(app::Message::CloseSearch),
                appearance::toolbar_action,
            ));
    }
    container(controls)
        .width(Fill)
        .center_y(m::HEADER_HEIGHT)
        .padding([0, 6])
        .into()
}

fn search_view(search: &app::Search) -> Element<'_, app::Message> {
    let mut results = column![].spacing(m::GAP_TINY);
    if let Some(page) = &search.page {
        if page.chats_unavailable {
            results = results
                .push(text("Some chats could not be searched.").style(appearance::muted_text));
        }
        if page.messages_unavailable {
            results =
                results.push(text("Messages could not be searched.").style(appearance::muted_text));
        }
        if page.hits.is_empty() {
            results = results.push(text("No matches on this page.").style(appearance::muted_text));
        }
        for hit in &page.hits {
            let mut label = column![text(hit.chat_title.as_ref())].width(Fill);
            if let Some(snippet) = &hit.snippet {
                label = label.push(
                    text(snippet.as_ref())
                        .size(ty::CAPTION)
                        .style(appearance::muted_text),
                );
            }
            results = results.push(focus_button(
                button(label).width(Fill).style(appearance::toolbar_action),
                Some(app::Message::OpenSearchHit {
                    chat_id: hit.chat_id,
                    message_id: hit.message_id,
                }),
                Some(format!("hit-{}-{}", hit.chat_id, hit.message_id.unwrap_or(0)).into()),
            ));
        }
        if page.next.is_some() {
            results = results.push(
                button("Next results")
                    .on_press_maybe((!search.loading()).then_some(app::Message::NextSearchPage)),
            );
        }
    }
    if search.loading() {
        results = results.push(text("Searching…").style(appearance::muted_text));
    }
    if let Some(error) = search.error {
        results = results.push(text(error).style(appearance::error_text));
    }
    column![
        search_bar(Some(search)),
        scrollable(container(results).padding(m::SIDEBAR_INSET))
            .id("search-results")
            .height(Fill)
    ]
    .spacing(m::GAP_TINY)
    .height(Fill)
    .into()
}

// Scrollable suppresses on_scroll when all rows fit. Inspect its layout on
// redraw so a short list and a long, scrolled list both request their avatars.
struct AvatarViewport<'a> {
    list: Element<'a, app::Message>,
    chats: &'a [ChatSummary],
    open_avatar: Option<i32>,
}

#[derive(Default)]
struct AvatarSources {
    visible: Vec<i32>,
    next: Vec<i32>,
}

#[derive(Default)]
struct ScrollOffset(f32);

impl Operation for ScrollOffset {
    fn traverse(&mut self, _: &mut dyn FnMut(&mut dyn Operation)) {}

    fn scrollable(
        &mut self,
        _: Option<&Id>,
        _: Rectangle,
        _: Rectangle,
        translation: Vector,
        _: &mut dyn operation::Scrollable,
    ) {
        self.0 = translation.y;
    }
}

impl Widget<app::Message, Theme, Renderer> for AvatarViewport<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<AvatarSources>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(AvatarSources::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.list)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.list]);
    }

    fn size(&self) -> Size<Length> {
        self.list.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.list
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.list
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, app::Message>,
        viewport: &Rectangle,
    ) {
        let list = self.list.as_widget_mut();
        if matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))
        ) {
            let mut messages = Vec::new();
            let mut rows = Shell::new(&mut messages);
            list.update(
                &mut tree.children[0],
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                &mut rows,
                viewport,
            );
            shell.merge(rows, |message| match (message, cursor.position()) {
                (app::Message::ChatMenuRequested(chat_id), Some(position)) => {
                    app::Message::OpenChatMenu(chat_id, position)
                }
                (other, _) => other,
            });
        } else {
            list.update(
                &mut tree.children[0],
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
        if matches!(event, Event::Window(window::Event::RedrawRequested(_))) {
            let mut offset = ScrollOffset::default();
            list.operate(&mut tree.children[0], layout, renderer, &mut offset);
            let sources = tree.state.downcast_mut::<AvatarSources>();
            let bounds = layout.bounds();
            let visible = bounds
                .intersection(viewport)
                .map(|clip| (clip.y - bounds.y + offset.0, clip.height));
            collect_avatar_sources(&mut sources.next, self.chats, self.open_avatar, visible);
            if sources.visible != sources.next {
                sources.visible.clone_from(&sources.next);
                shell.publish(app::Message::VisibleChatAvatarsChanged(
                    sources.visible.clone(),
                ));
            }
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.list.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.list.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, app::Message, Theme, Renderer>> {
        self.list.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

fn collect_avatar_sources(
    sources: &mut Vec<i32>,
    chats: &[ChatSummary],
    open_avatar: Option<i32>,
    visible: Option<(f32, f32)>,
) {
    sources.clear();
    sources.extend(open_avatar);
    if let Some((top, height)) = visible {
        let row_height = m::CHAT_ROW_HEIGHT as f32;
        let top = top - f32::from(m::SIDEBAR_INSET);
        let first = (top / row_height).floor().max(0.0) as usize;
        let end = ((top + height) / row_height).ceil().max(0.0) as usize;
        for file_id in chats
            .iter()
            .take(end)
            .skip(first)
            .filter_map(|chat| chat.avatar_file_id)
        {
            if !sources.contains(&file_id) {
                sources.push(file_id);
                if sources.len() == AVATAR_VISIBLE_LIMIT {
                    break;
                }
            }
        }
    }
}

fn chat_row<'a>(
    state: &app::State,
    chat: &'a ChatSummary,
    forwarding: bool,
) -> Element<'a, app::Message> {
    let selected = state.open_chat_id() == Some(chat.id);
    let preview = single_line_preview(&chat.last_message_preview);
    let destination = if forwarding {
        (chat.can_receive_forwards && !state.forward_pending() && !selected)
            .then_some(app::Message::SelectForwardDestination(chat.id))
    } else {
        Some(app::Message::OpenChat(chat.id))
    };
    let kind = match chat.kind {
        crate::domain::ChatKind::Private => None,
        crate::domain::ChatKind::Group => Some("◇"),
        crate::domain::ChatKind::Channel => Some("▱"),
    };
    let mut heading = row![]
        .extend(state.chat_is_muted(chat).then(|| {
            tooltip(
                text("♩̸").size(12),
                text("Notifications muted").size(12),
                tooltip::Position::Top,
            )
            .into()
        }))
        .extend(chat.is_pinned.then(|| {
            tooltip(
                text("📌").size(12),
                text("Pinned chat").size(12),
                tooltip::Position::Top,
            )
            .into()
        }))
        .extend(kind.map(|marker| {
            tooltip(
                text(marker).size(12).style(move |theme| {
                    if selected {
                        text::Style::default()
                    } else {
                        appearance::muted_text(theme)
                    }
                }),
                text(chat.kind.label()).size(12),
                tooltip::Position::FollowCursor,
            )
            .delay(std::time::Duration::from_millis(450))
            .style(appearance::popup)
            .into()
        }))
        .push(labels::line(
            chat_title(chat),
            ty::HEADING_FONT,
            ty::ROW_TITLE,
            19.0,
            false,
        ))
        .align_y(iced::Alignment::Center)
        .spacing(m::GAP_INLINE);
    let mark = chat
        .last_message_id
        .filter(|_| chat.last_message_is_outgoing)
        .and_then(|id| delivery_mark(id, chat.last_read_outbox_message_id));
    let use_muted = destination.is_some() && !selected;
    if chat.last_message_date.is_some() || mark.is_some() {
        let prefix = match mark {
            Some("✓✓") => "✓✓ ",
            Some(_) => "✓ ",
            None => "",
        };
        let date = dates::dialog_date(chat.last_message_date, state.reference_timestamp());
        let mut time = text(format!("{prefix}{date}")).size(ty::DIALOG_METADATA);
        if use_muted {
            time = time.style(appearance::muted_text);
        }
        heading = heading.push(time);
    }
    let preview = labels::line(preview, ty::BODY_FONT, ty::PREVIEW, 17.0, use_muted);
    let details: Element<'_, _> = if chat.unread_count == 0 {
        preview
    } else {
        row![preview, unread_badge(chat.unread_count),]
            .align_y(iced::Alignment::Center)
            .spacing(m::GAP_INLINE)
            .into()
    };
    let button = button(
        row![
            if selected {
                Element::from(
                    container(space())
                        .width(2)
                        .height(20)
                        .style(appearance::badge),
                )
            } else {
                Element::from(space().width(2).height(20))
            },
            chat_avatar(state, chat),
            column![heading, details].spacing(m::GAP_TINY).width(Fill),
        ]
        .spacing(m::GAP)
        .align_y(iced::Alignment::Center),
    )
    .padding(m::CHAT_ROW_PADDING)
    .height(m::CHAT_ROW_HEIGHT)
    .width(iced::Length::Fill)
    .clip(true)
    .style(move |theme, status| appearance::chat_button(theme, status, selected));
    let button = focus_button(
        button,
        destination,
        Some(format!("chat-{}", chat.id).into()),
    );
    if forwarding {
        button
    } else {
        mouse_area(button)
            .on_right_press(app::Message::ChatMenuRequested(chat.id))
            .into()
    }
}

fn unread_badge(count: u32) -> Element<'static, app::Message> {
    let label = if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    };
    let badge = container(text(label).size(ty::CAPTION))
        .center(if count > 99 { 30 } else { 20 })
        .height(20)
        .style(appearance::badge);
    if count > 99 {
        tooltip(
            badge,
            text(format!("{count} unread")).size(12),
            tooltip::Position::FollowCursor,
        )
        .delay(std::time::Duration::from_millis(450))
        .style(appearance::popup)
        .into()
    } else {
        badge.into()
    }
}

fn single_line_preview(message: &str) -> Cow<'_, str> {
    let mut previous_was_whitespace = true;
    if !message.chars().any(|character| {
        let whitespace = character.is_whitespace();
        let needs_normalizing = whitespace && (previous_was_whitespace || character != ' ');
        previous_was_whitespace = whitespace;
        needs_normalizing
    }) {
        return Cow::Borrowed(message);
    }

    let mut preview = String::with_capacity(message.len());
    let mut previous_was_whitespace = true;

    for character in message.chars() {
        if character.is_whitespace() {
            if !previous_was_whitespace {
                preview.push(' ');
            }
            previous_was_whitespace = true;
        } else {
            preview.push(character);
            previous_was_whitespace = false;
        }
    }

    Cow::Owned(preview)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::{Font, Pixels, advanced::clipboard, widget::space};
    use std::time::Instant;

    #[test]
    fn reports_avatars_initially_and_only_for_the_scrolled_viewport() {
        let chats = (1..=4)
            .map(|id| ChatSummary {
                id,
                is_saved_messages: false,
                kind: crate::domain::ChatKind::Private,
                title: String::new(),
                avatar_file_id: Some(id as i32),
                last_message_id: None,
                last_message_date: None,
                last_message_is_outgoing: false,
                last_message_preview: String::new(),
                unread_count: 0,
                last_read_inbox_message_id: 0,
                last_read_outbox_message_id: None,
                position: 100 - id,
                is_pinned: false,
                is_archived: false,
                notifications: Default::default(),
                can_receive_forwards: true,
            })
            .collect::<Vec<_>>();
        let rows = iced::widget::Column::from_vec(
            chats
                .iter()
                .map(|_| space().height(m::CHAT_ROW_HEIGHT).width(Fill).into())
                .collect(),
        )
        .padding(m::SIDEBAR_INSET)
        .width(Fill);
        let mut widget = Element::new(AvatarViewport {
            list: scrollable(rows)
                .width(Fill)
                .height(Fill)
                .id(app::CHAT_LIST_SCROLL_ID)
                .into(),
            chats: &chats,
            open_avatar: Some(1),
        });
        let renderer = Renderer::new(Font::default(), Pixels(16.0));
        let mut tree = Tree::new(&widget);
        for (height, scroll, expected) in [
            (300.0, 0.0, &[1, 2, 3, 4][..]),
            (124.0, 0.0, &[1, 2][..]),
            (124.0, 126.0, &[1, 3, 4][..]),
        ] {
            let size = Size::new(240.0, height);
            let node = widget.as_widget_mut().layout(
                &mut tree,
                &renderer,
                &layout::Limits::new(Size::ZERO, size),
            );
            let view = Layout::new(&node);
            widget.as_widget_mut().operate(
                &mut tree,
                view,
                &renderer,
                &mut operation::scrollable::scroll_to(
                    Id::new(app::CHAT_LIST_SCROLL_ID),
                    operation::scrollable::AbsoluteOffset {
                        x: None,
                        y: Some(scroll),
                    },
                ),
            );
            let mut events = Vec::new();
            widget.as_widget_mut().update(
                &mut tree,
                &Event::Window(window::Event::RedrawRequested(Instant::now())),
                view,
                mouse::Cursor::Unavailable,
                &renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut events),
                &Rectangle::with_size(size),
            );
            assert!(
                matches!(events.as_slice(), [app::Message::VisibleChatAvatarsChanged(files)] if files == expected)
            );
        }
    }
}
