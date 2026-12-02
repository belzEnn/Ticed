use super::{dates, delivery_mark, history::HistoryEvent};
use crate::app::{DocumentStatus, MediaViewerStatus};
use crate::domain::{
    ChatKind, ChatMessage, ChatSummary, Document, MediaKind, MediaPreview, MediaViewProgress,
    MessageAddress, MessageLink, SendStatus, TextRun, TextStyle, conceal_spoilers, spoiler_mask,
};
use crate::ui::theme::{appearance, colors, metrics as m, typography as ty};
use iced::{
    Border, Color, ContentFit, Element, Fill, Font, Rectangle,
    advanced::Layout,
    alignment::Horizontal,
    font, mouse,
    widget::{button, column, container, image, mouse_area, rich_text, row, span, stack, text},
};
use std::{
    borrow::Cow,
    hash::{DefaultHasher, Hash, Hasher},
};

#[derive(Clone, Copy, Default, Hash)]
pub(super) struct Grouping {
    pub previous: bool,
    pub next: bool,
}

#[derive(Clone, Copy)]
pub(super) struct RowStyle {
    pub link: Color,
    pub group: Grouping,
    pub max_width: f32,
}

pub(super) fn layout_signature(
    chat: &ChatSummary,
    message: &ChatMessage,
    group: Grouping,
    document_status: Option<DocumentStatus>,
    voice_status: Option<MediaViewerStatus>,
) -> u64 {
    let mut hash = DefaultHasher::new();
    group.hash(&mut hash);
    std::mem::discriminant(&chat.kind).hash(&mut hash);
    chat.last_read_outbox_message_id.is_some().hash(&mut hash);
    message.sender_name.hash(&mut hash);
    message.text.hash(&mut hash);
    message.text_runs.hash(&mut hash);
    message.spoilers_revealed.hash(&mut hash);
    message.is_outgoing.hash(&mut hash);
    message.send_status.hash(&mut hash);
    message.is_text.hash(&mut hash);
    message
        .media
        .as_ref()
        .map(|media| (media.kind, media.width, media.height, media.caption_above))
        .hash(&mut hash);
    if let Some(voice_status) = voice_status {
        std::mem::discriminant(&voice_status).hash(&mut hash);
        match voice_status {
            MediaViewerStatus::Transferring(progress) => {
                std::mem::discriminant(&progress).hash(&mut hash);
            }
            MediaViewerStatus::Failed(error) => error.hash(&mut hash),
            _ => {}
        }
    }
    if let Some(document) = message
        .media
        .as_ref()
        .and_then(|media| media.document.as_ref())
    {
        document.hash(&mut hash);
        message.can_save.hash(&mut hash);
        document_status
            .as_ref()
            .map(std::mem::discriminant)
            .hash(&mut hash);
    }
    message.is_edited.hash(&mut hash);
    message.date.hash(&mut hash);
    message.forwarded_from.hash(&mut hash);
    outgoing_check_mark(message, chat.last_read_outbox_message_id).hash(&mut hash);
    message.reply.as_deref().map(reply_text).hash(&mut hash);
    hash.finish()
}

pub(super) fn view<'a>(
    chat: &ChatSummary,
    message: &'a ChatMessage,
    style: RowStyle,
    preview: Option<&image::Handle>,
    document_status: Option<DocumentStatus>,
    voice_status: Option<MediaViewerStatus>,
) -> Element<'a, HistoryEvent> {
    let address = MessageAddress {
        chat_id: chat.id,
        message_id: message.id,
    };
    let content = if message.is_text || message.media.is_some() {
        Content::Text {
            text: &message.text,
            runs: &message.text_runs,
            links: &message.links,
            spoilers_revealed: message.spoilers_revealed,
        }
    } else {
        Content::Placeholder(&message.text)
    };
    let outgoing = message.is_outgoing;
    let link = style.link;
    let mut body = column![].spacing(m::GAP_TINY);
    if show_sender(chat, message, style.group) {
        body = body.push(
            text(&message.sender_name)
                .size(ty::CAPTION)
                .font(ty::HEADING_FONT),
        );
    }
    if let Some(origin) = &message.forwarded_from {
        body = body.push(column![
            text("Forwarded from")
                .size(ty::CAPTION)
                .style(appearance::muted_text),
            text(origin.as_ref())
                .size(ty::PREVIEW)
                .font(ty::HEADING_FONT),
        ]);
    }
    if let Some(reply) = &message.reply {
        let (sender, snippet) = reply_text(reply);
        let preview = reply_preview(sender, snippet, iced::Shrink);
        if reply.chat_id == address.chat_id && reply.message_id > 0 && reply.preview.is_some() {
            body = body.push(
                mouse_area(preview)
                    .on_press(HistoryEvent::GoToReply(MessageAddress {
                        chat_id: reply.chat_id,
                        message_id: reply.message_id,
                    }))
                    .interaction(mouse::Interaction::Pointer),
            );
        } else {
            body = body.push(preview);
        }
    }
    let check = outgoing_check_mark(message, chat.last_read_outbox_message_id);
    let status = message.is_outgoing.then_some(message.send_status);
    let meta = (message.date > 0 || message.is_edited || status.is_some())
        .then(|| metadata(message, check, status));
    if let Some(media) = &message.media {
        if media.caption_above && !message.text.is_empty() {
            body = body.push(content.view(address, link));
        }
        let can_open = message.can_reference && !media.hidden && media.viewer.is_some();
        if let MediaKind::Voice { duration_seconds } = media.kind {
            body = body.push(voice_row(
                address,
                duration_seconds,
                can_open && !message.media_protected,
                voice_status,
            ));
        } else if let Some(document) = &media.document {
            body = body.push(document_row(
                document,
                address,
                message.can_reference
                    && message.can_save
                    && !media.hidden
                    && !message.media_protected,
                document_status.unwrap_or(DocumentStatus::Ready),
            ));
        } else {
            let thumbnail = media_preview(media, preview);
            body = if can_open {
                body.push(
                    mouse_area(thumbnail)
                        .on_press(HistoryEvent::OpenMedia(address))
                        .interaction(mouse::Interaction::Pointer),
                )
            } else {
                body.push(thumbnail)
            };
        }
        if media.caption_above || message.text.is_empty() {
            body = body.extend(meta);
        } else {
            body = body.push(content_with_metadata(content.view(address, link), meta));
        }
    } else {
        body = body.push(content_with_metadata(content.view(address, link), meta));
    }
    let radius = bubble_radius(style.group, outgoing);
    let bubble = container(body)
        .style(move |theme| appearance::bubble(theme, outgoing, radius))
        .padding(m::MESSAGE_PADDING)
        .max_width(style.max_width);
    let bubble = if message.can_reference {
        let area = mouse_area(bubble).on_right_press(HistoryEvent::OpenMenu {
            chat_id: address.chat_id,
            message_id: address.message_id,
        });
        if matches!(
            voice_status,
            Some(MediaViewerStatus::Waiting | MediaViewerStatus::Transferring(_))
        ) {
            area.on_release(HistoryEvent::StopVoice(address))
                .interaction(mouse::Interaction::Pointer)
                .into()
        } else {
            area.into()
        }
    } else {
        Element::from(bubble)
    };
    let alignment = if outgoing {
        Horizontal::Right
    } else {
        Horizontal::Left
    };
    // Each message owns one variable-height child in the history column.
    let gap = if style.group.previous {
        m::MESSAGE_GROUP_GAP
    } else {
        m::MESSAGE_GAP
    };
    container(bubble)
        .padding(iced::Padding::ZERO.top(gap))
        .width(Fill)
        .align_x(alignment)
        .into()
}

fn bubble_radius(group: Grouping, outgoing: bool) -> iced::border::Radius {
    let large = m::BUBBLE_RADIUS;
    let top = if group.previous { 5.0 } else { large };
    let bottom = if group.next { 5.0 } else { large };
    if outgoing {
        iced::border::radius(large)
            .top_right(top)
            .bottom_right(bottom)
    } else {
        iced::border::radius(large)
            .top_left(top)
            .bottom_left(bottom)
    }
}

fn show_sender(chat: &ChatSummary, message: &ChatMessage, group: Grouping) -> bool {
    !message.is_outgoing
        && chat.kind != ChatKind::Private
        && !group.previous
        && !message.sender_name.is_empty()
}

pub(super) fn video_preview_bounds(
    chat: &ChatSummary,
    message: &ChatMessage,
    row: Layout<'_>,
) -> Option<Rectangle> {
    let media = message.media.as_ref()?;
    let preview_index = usize::from(show_sender(chat, message, Grouping::default()))
        + usize::from(message.forwarded_from.is_some())
        + usize::from(message.reply.is_some())
        + usize::from(media.caption_above && !message.text.is_empty());
    // The row wraps the bubble, and the bubble wraps the message column.
    let body = row.children().next()?.children().next()?;
    body.children()
        .nth(preview_index)
        .map(|preview| preview.bounds())
}

fn content_with_metadata<'a>(
    content: Element<'a, HistoryEvent>,
    metadata: Option<Element<'a, HistoryEvent>>,
) -> Element<'a, HistoryEvent> {
    match metadata {
        Some(metadata) => row![content, metadata]
            .spacing(m::GAP)
            .align_y(iced::alignment::Vertical::Bottom)
            .wrap()
            .align_x(Horizontal::Right)
            .vertical_spacing(m::GAP_TINY)
            .into(),
        None => content,
    }
}

fn document_row(
    document: &Document,
    address: MessageAddress,
    allowed: bool,
    status: DocumentStatus,
) -> Element<'_, HistoryEvent> {
    let download =
        (allowed && document.file_id.is_some()).then_some(HistoryEvent::DownloadDocument(address));
    let (label, action, detail) = match status {
        DocumentStatus::Ready => ("Download", download, None),
        DocumentStatus::Busy => ("Download", None, None),
        DocumentStatus::Downloading(progress) => {
            let detail = if let Some(total) = progress.total.filter(|&total| total > 0) {
                format!(
                    "{}%",
                    (progress.downloaded.saturating_mul(100) / total).min(100)
                )
            } else {
                download_size(progress.downloaded)
            };
            (
                "Cancel",
                Some(HistoryEvent::CancelDocument(address)),
                Some(detail),
            )
        }
        DocumentStatus::Cancelling => ("Cancelling…", None, None),
        DocumentStatus::Saved => (
            "Download again",
            download,
            Some("Saved to Downloads".into()),
        ),
        DocumentStatus::Failed(error) => ("Retry", download, Some(error.into())),
    };
    let info = detail.or_else(|| document.size.map(download_size));
    let mut content = column![text(document.name.as_ref())].spacing(m::GAP_TINY);
    if let Some(info) = info {
        content = content.push(text(info).size(ty::CAPTION).style(appearance::muted_text));
    }
    if download_button_visible(allowed, document, status) {
        content = content.push(button(label).on_press_maybe(action));
    }
    content.into()
}

fn voice_row(
    address: MessageAddress,
    duration_seconds: u32,
    can_open: bool,
    status: Option<MediaViewerStatus>,
) -> Element<'static, HistoryEvent> {
    let stop = HistoryEvent::StopVoice(address);
    let play = HistoryEvent::OpenMedia(address);
    let (label, detail, action) = match status {
        Some(MediaViewerStatus::Waiting) => ("Cancel", "Opening…".to_owned(), stop),
        Some(MediaViewerStatus::Transferring(MediaViewProgress::Downloading {
            downloaded,
            total,
        })) => {
            let detail = total.filter(|&total| total > 0).map_or_else(
                || "Downloading…".to_owned(),
                |total| {
                    let percent = downloaded.saturating_mul(100) / total;
                    format!("Downloading {}%", percent.min(100))
                },
            );
            ("Cancel", detail, stop)
        }
        Some(MediaViewerStatus::Transferring(MediaViewProgress::Playing)) => {
            ("Stop", "Playing".to_owned(), stop)
        }
        Some(MediaViewerStatus::Failed(error)) => ("Retry", error.to_owned(), play),
        _ => (
            "Play",
            format!("Voice message · {}", media_duration(duration_seconds)),
            play,
        ),
    };
    row![
        button(label).on_press_maybe(can_open.then_some(action)),
        text(detail).size(ty::CAPTION).style(appearance::muted_text),
    ]
    .align_y(iced::Alignment::Center)
    .spacing(m::GAP_INLINE)
    .into()
}

fn download_button_visible(allowed: bool, document: &Document, status: DocumentStatus) -> bool {
    (allowed && document.file_id.is_some())
        || matches!(
            status,
            DocumentStatus::Downloading(_) | DocumentStatus::Cancelling
        )
}

fn download_size(size: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * KIB;
    const GIB: u64 = KIB * MIB;
    match size {
        GIB.. => format!("{:.1} GiB", size as f64 / GIB as f64),
        MIB.. => format!("{:.1} MiB", size as f64 / MIB as f64),
        KIB.. => format!("{:.1} KiB", size as f64 / KIB as f64),
        _ => format!("{size} B"),
    }
}

fn media_preview<'a>(
    media: &MediaPreview,
    preview: Option<&image::Handle>,
) -> Element<'a, HistoryEvent> {
    let aspect = (media.width as f32 / media.height as f32).clamp(0.25, 4.0);
    let max_edge = if media.kind == MediaKind::Sticker {
        112.0
    } else {
        240.0
    };
    let width = (max_edge * aspect.min(1.0)).max(80.0);
    let height = (max_edge / aspect.max(1.0)).max(60.0);
    let body: Element<'a, HistoryEvent> = if let Some(handle) = preview {
        image(handle.clone())
            .width(Fill)
            .height(Fill)
            .content_fit(ContentFit::Contain)
            .into()
    } else {
        let label = if media.hidden {
            "Hidden media"
        } else {
            media.kind.label()
        };
        text(label)
            .size(ty::CAPTION)
            .style(appearance::muted_text)
            .into()
    };
    let thumbnail = container(body)
        .width(width)
        .height(height)
        .align_x(Horizontal::Center)
        .align_y(iced::alignment::Vertical::Center)
        .style(appearance::surface);
    if let MediaKind::Video { duration_seconds } = media.kind
        && duration_seconds > 0
        && !media.hidden
    {
        let badge = container(
            text(media_duration(duration_seconds))
                .size(ty::CAPTION)
                .color(Color::WHITE),
        )
        .padding([m::GAP_TINY as f32, m::GAP_INLINE as f32])
        .style(|_| container::Style {
            background: Some(Color::BLACK.scale_alpha(0.75).into()),
            border: Border::default().rounded(m::BADGE_RADIUS),
            ..container::Style::default()
        });
        return stack![thumbnail, container(badge).padding(m::GAP_INLINE as f32)].into();
    }
    thumbnail.into()
}

pub(super) fn media_duration(seconds: u32) -> String {
    let hours = seconds / 3600;
    let minutes = seconds / 60 % 60;
    let seconds = seconds % 60;
    if hours == 0 {
        format!("{minutes}:{seconds:02}")
    } else {
        format!("{hours}:{minutes:02}:{seconds:02}")
    }
}

fn metadata<'a>(
    message: &ChatMessage,
    check: Option<&'static str>,
    status: Option<SendStatus>,
) -> Element<'a, HistoryEvent> {
    let prefix = if message.is_edited { "edited " } else { "" };
    let suffix = match (status, check) {
        (Some(SendStatus::Sending), _) => " ◷",
        (Some(SendStatus::Failed(_)), _) => " !",
        (Some(SendStatus::Sent), Some("✓✓")) => " ✓✓",
        (Some(SendStatus::Sent), Some("✓")) => " ✓",
        _ => "",
    };
    let clock = dates::clock(message.date);
    let outgoing = message.is_outgoing;
    let timestamp = text(format!("{prefix}{clock}{suffix}").trim().to_owned())
        .size(ty::MESSAGE_METADATA)
        .line_height(text::LineHeight::Absolute(iced::Pixels(16.0)))
        .style(move |theme| appearance::bubble_metadata(theme, outgoing));
    if let Some(SendStatus::Failed(reason)) = status {
        column![
            timestamp,
            text(format!("Failed · {}", reason.label()))
                .size(ty::MESSAGE_METADATA)
                .style(appearance::error_text),
        ]
        .into()
    } else {
        timestamp.into()
    }
}

#[derive(Clone, Copy)]
enum Content<'a> {
    Text {
        text: &'a str,
        runs: &'a [TextRun],
        links: &'a [MessageLink],
        spoilers_revealed: bool,
    },
    Placeholder(&'a str),
}

impl<'a> Content<'a> {
    fn view(self, address: MessageAddress, link: Color) -> Element<'a, HistoryEvent> {
        match self {
            Self::Text {
                text,
                runs,
                links,
                spoilers_revealed,
            } => message_text(address, text, runs, links, spoilers_revealed, link),
            Self::Placeholder(label) => text(label)
                .size(ty::MESSAGE_SIZE)
                .line_height(ty::MESSAGE_LINE_HEIGHT)
                .style(appearance::muted_text)
                .wrapping(text::Wrapping::WordOrGlyph)
                .into(),
        }
    }
}

fn message_text<'a>(
    address: MessageAddress,
    text_value: &'a str,
    runs: &'a [TextRun],
    links: &'a [MessageLink],
    spoilers_revealed: bool,
    link: Color,
) -> Element<'a, HistoryEvent> {
    let plain = || {
        let content = if spoilers_revealed {
            Cow::Borrowed(text_value)
        } else {
            conceal_spoilers(text_value, runs)
        };
        let widget = match content {
            Cow::Borrowed(fragment) => text(fragment),
            Cow::Owned(fragment) => text(fragment),
        };
        widget
            .size(ty::MESSAGE_SIZE)
            .line_height(ty::MESSAGE_LINE_HEIGHT)
            .wrapping(text::Wrapping::WordOrGlyph)
            .into()
    };
    if runs.is_empty() {
        return plain();
    }

    let mut start = 0;
    let mut spans = Vec::with_capacity(runs.len());
    let mut has_actions = false;
    for run in runs {
        let Some(fragment) = text_value.get(start..run.end) else {
            return plain();
        };
        if !spoilers_revealed && run.style.contains(TextStyle::SPOILER) {
            has_actions = true;
            spans.push(spoiler_span(fragment));
        } else {
            let mut segment = message_span(fragment, run.style, link);
            if run.style.contains(TextStyle::LINK) && !links.is_empty() {
                let index = links.partition_point(|item| item.end <= start);
                if let Some(target) = links.get(index)
                    && start >= target.start
                    && run.end <= target.end
                    && (spoilers_revealed || !target.hidden(runs))
                {
                    has_actions = true;
                    segment = segment.link(SpanAction::OpenLink(index));
                }
            }
            spans.push(segment);
        }
        start = run.end;
    }
    if start != text_value.len() {
        return plain();
    }
    let rich = rich_text(spans)
        .size(ty::MESSAGE_SIZE)
        .line_height(ty::MESSAGE_LINE_HEIGHT)
        .wrapping(text::Wrapping::WordOrGlyph);
    if has_actions {
        rich.on_link_click(move |action| match action {
            SpanAction::RevealSpoilers => HistoryEvent::RevealSpoilers(address),
            SpanAction::OpenLink(index) => HistoryEvent::OpenLink(address, index),
        })
        .into()
    } else {
        rich.into()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpanAction {
    RevealSpoilers,
    OpenLink(usize),
}

fn spoiler_span(fragment: &str) -> text::Span<'_, SpanAction, Font> {
    span(spoiler_mask(fragment))
        .background(colors::HIGHLIGHT)
        .link(SpanAction::RevealSpoilers)
}

fn message_span(
    fragment: &str,
    style: TextStyle,
    link_color: Color,
) -> text::Span<'_, SpanAction, Font> {
    let bold = style.contains(TextStyle::BOLD);
    let italic = style.contains(TextStyle::ITALIC);
    let pre = style.contains(TextStyle::PRE);
    let monospace = pre || style.contains(TextStyle::CODE);
    let link = style.contains(TextStyle::LINK);
    let mut segment = span(fragment)
        .underline(link || style.contains(TextStyle::UNDERLINE))
        .strikethrough(style.contains(TextStyle::STRIKETHROUGH));
    if bold || italic || monospace {
        let mut font = if monospace {
            ty::CODE_FONT
        } else {
            ty::BODY_FONT
        };
        if bold {
            font.weight = font::Weight::Bold;
        }
        if italic {
            font.style = font::Style::Italic;
        }
        segment = segment.font(font);
    }
    if monospace {
        segment = segment.background(if pre { colors::HIGHLIGHT } else { colors::CODE });
    }
    if link {
        segment = segment.color(link_color);
    }
    segment
}

fn outgoing_check_mark(message: &ChatMessage, read_through: Option<i64>) -> Option<&'static str> {
    if message.is_outgoing && message.can_reference {
        delivery_mark(message.id, read_through)
    } else {
        None
    }
}

fn reply_text(reply: &crate::domain::MessageReply) -> (Option<&str>, &str) {
    let sender = reply
        .preview
        .as_ref()
        .and_then(|preview| preview.sender_name.as_deref());
    (sender, reply.display_text())
}

pub(super) fn reply_preview<'a, Message: 'a>(
    sender: Option<&str>,
    snippet: impl iced::widget::text::IntoFragment<'a>,
    width: iced::Length,
) -> Element<'a, Message> {
    let label = sender.map_or(Cow::Borrowed("Reply"), |sender| {
        Cow::Owned(format!("Reply to {sender}"))
    });
    let contents = column![
        text(label)
            .size(ty::CAPTION)
            .style(text::primary)
            .wrapping(text::Wrapping::None),
        text(snippet)
            .size(ty::CAPTION)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(m::GAP_TINY);
    container(container(contents).width(width).clip(true))
        .width(width)
        .padding(m::QUOTE_PADDING)
        .style(appearance::quote)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::{
        Event, Point, Renderer, Size,
        advanced::{Shell, layout, widget::Tree},
    };

    #[test]
    fn clicking_the_voice_caption_stops_the_playing_message() {
        use crate::domain::{ChatKind, MediaViewSource};
        use iced::{Pixels, advanced::clipboard};

        let chat = ChatSummary {
            id: 1,
            is_saved_messages: false,
            kind: ChatKind::Private,
            title: "Chat".into(),
            avatar_file_id: None,
            last_message_id: None,
            last_message_date: None,
            last_message_is_outgoing: false,
            last_message_preview: String::new(),
            unread_count: 0,
            last_read_inbox_message_id: 0,
            last_read_outbox_message_id: Some(0),
            position: 0,
            can_receive_forwards: true,
        };
        let message = ChatMessage {
            id: 7,
            date: 0,
            sender_name: String::new(),
            sender_id: None,
            text: "A caption outside the Stop button".into(),
            links: Box::default(),
            text_runs: Box::default(),
            is_outgoing: false,
            send_status: SendStatus::Sent,
            can_reference: true,
            is_text: false,
            media: Some(MediaPreview {
                kind: MediaKind::Voice {
                    duration_seconds: 3,
                },
                width: 4,
                height: 3,
                hidden: false,
                caption_above: false,
                source: None,
                video: None,
                viewer: Some(MediaViewSource::Voice { file_id: 15 }),
                document: None,
            }),
            media_protected: false,
            can_save: true,
            is_edited: false,
            spoilers_revealed: false,
            reply: None,
            forwarded_from: None,
        };
        let status = MediaViewerStatus::Transferring(MediaViewProgress::Playing);
        let mut row = view(
            &chat,
            &message,
            RowStyle {
                link: Color::BLACK,
                group: Grouping::default(),
                max_width: 400.0,
            },
            None,
            None,
            Some(status),
        );
        let renderer = Renderer::new(Font::default(), Pixels(16.0));
        let mut tree = Tree::new(&row);
        let size = Size::new(360.0, 150.0);
        let node = row.as_widget_mut().layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, size),
        );
        let layout = Layout::new(&node);
        let caption = layout.child(0).child(0).child(1).bounds().center();
        let mut events = Vec::new();
        for event in [
            mouse::Event::ButtonPressed(mouse::Button::Left),
            mouse::Event::ButtonReleased(mouse::Button::Left),
        ] {
            row.as_widget_mut().update(
                &mut tree,
                &Event::Mouse(event),
                layout,
                mouse::Cursor::Available(caption),
                &renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut events),
                &Rectangle::with_size(size),
            );
        }
        assert!(matches!(
            events.as_slice(),
            [HistoryEvent::StopVoice(MessageAddress {
                chat_id: 1,
                message_id: 7
            })]
        ));
    }

    #[test]
    fn loaded_previews_draw_without_changing_layout_bounds() {
        use iced::{
            Pixels, Rectangle, Renderer, Size, Theme,
            advanced::renderer::{self, Headless},
        };

        for kind in [
            MediaKind::Photo,
            MediaKind::Video {
                duration_seconds: 74,
            },
        ] {
            let media = MediaPreview {
                kind,
                width: 320,
                height: 240,
                hidden: false,
                caption_above: false,
                source: None,
                video: None,
                viewer: None,
                document: None,
            };
            let handle = image::Handle::from_rgba(1, 1, vec![255, 0, 255, 255]);
            let mut renderer = Renderer::new(Font::default(), Pixels(16.0));
            let size = Size::new(300.0, 260.0);
            let limits = layout::Limits::new(Size::ZERO, size);
            let mut placeholder = media_preview(&media, None);
            let mut tree = Tree::new(&placeholder);
            let before = placeholder
                .as_widget_mut()
                .layout(&mut tree, &renderer, &limits);
            let mut loaded = media_preview(&media, Some(&handle));
            tree.diff(&loaded);
            let after = loaded.as_widget_mut().layout(&mut tree, &renderer, &limits);
            assert_eq!(before.size(), after.size());
            assert_eq!(after.size(), Size::new(240.0, 180.0));

            let theme = Theme::Light;
            loaded.as_widget().draw(
                &tree,
                &mut renderer,
                &theme,
                &renderer::Style {
                    text_color: Color::BLACK,
                },
                Layout::new(&after),
                mouse::Cursor::Unavailable,
                &Rectangle::with_size(size),
            );
            let pixels = renderer.screenshot(Size::new(300, 260), 1.0, Color::WHITE);
            let center = 4 * (90 * 300 + 120);
            assert_eq!(&pixels[center..center + 4], &[255, 0, 255, 255]);
            let has_badge = (0..25).any(|y| {
                (0..45).any(|x| {
                    let offset = 4 * (y * 300 + x);
                    pixels[offset..offset + 3]
                        .iter()
                        .all(|&component| component < 120)
                })
            });
            assert_eq!(has_badge, matches!(kind, MediaKind::Video { .. }));
        }
        assert_eq!(media_duration(74), "1:14");
        assert_eq!(media_duration(3661), "1:01:01");
    }

    #[test]
    fn only_confirmed_outgoing_messages_in_private_chats_show_checks() {
        let mut message = ChatMessage {
            id: 42,
            date: 0,
            sender_name: "You".into(),
            sender_id: None,
            text: "Hello".into(),
            links: Box::default(),
            text_runs: Box::default(),
            is_outgoing: true,
            send_status: crate::domain::SendStatus::Sent,
            can_reference: true,
            is_text: true,
            media: None,
            media_protected: false,
            can_save: true,
            is_edited: false,
            spoilers_revealed: false,
            reply: None,
            forwarded_from: None,
        };
        assert_eq!(outgoing_check_mark(&message, Some(41)), Some("✓"));
        assert_eq!(outgoing_check_mark(&message, Some(42)), Some("✓✓"));
        assert_eq!(outgoing_check_mark(&message, Some(43)), Some("✓✓"));
        assert_eq!(outgoing_check_mark(&message, None), None);
        message.can_reference = false;
        assert_eq!(outgoing_check_mark(&message, Some(43)), None);
        message.can_reference = true;
        message.is_outgoing = false;
        assert_eq!(outgoing_check_mark(&message, Some(43)), None);
    }

    #[test]
    fn span_keeps_preformatted_whitespace_and_combines_visual_styles() {
        let formatted = message_span(
            "a\n  b",
            TextStyle::PRE.union(TextStyle::BOLD),
            Color::BLACK,
        );
        let font = formatted.font.unwrap();
        assert_eq!(font.family, Font::MONOSPACE.family);
        assert_eq!(font.weight, font::Weight::Bold);
        assert_eq!(formatted.text.as_ref(), "a\n  b");
        assert!(formatted.highlight.is_some());

        let link = message_span(
            "link",
            TextStyle::LINK
                .union(TextStyle::ITALIC)
                .union(TextStyle::STRIKETHROUGH),
            Color::BLACK,
        );
        assert!(link.underline && link.strikethrough && link.color.is_some());
        assert_eq!(link.font.unwrap().style, font::Style::Italic);
    }

    #[test]
    fn concealed_span_handles_a_click_without_exposing_its_text() {
        use crate::domain::TextRun;
        use iced::{Pixels, advanced::clipboard};

        let hidden = spoiler_span("🙂 x");
        assert_eq!(hidden.text.as_ref(), "• •");
        let address = MessageAddress {
            chat_id: 17,
            message_id: 42,
        };
        let text = "secret🙂";
        let runs = [TextRun {
            end: text.len(),
            style: TextStyle::SPOILER.union(TextStyle::LINK),
        }];
        let links = [MessageLink {
            start: 0,
            end: text.len(),
            target: crate::domain::ChatLink::Web("https://example.org".into()),
        }];
        for revealed in [false, true] {
            let mut content = message_text(address, text, &runs, &links, revealed, Color::BLACK);
            let renderer = Renderer::new(Font::default(), Pixels(16.0));
            let mut tree = Tree::new(&content);
            let size = Size::new(320.0, 100.0);
            let node = content.as_widget_mut().layout(
                &mut tree,
                &renderer,
                &layout::Limits::new(Size::ZERO, size),
            );
            let mut events = Vec::new();
            for event in [
                mouse::Event::ButtonPressed(mouse::Button::Left),
                mouse::Event::ButtonReleased(mouse::Button::Left),
            ] {
                content.as_widget_mut().update(
                    &mut tree,
                    &Event::Mouse(event),
                    Layout::new(&node),
                    mouse::Cursor::Available(Point::new(5.0, 5.0)),
                    &renderer,
                    &mut clipboard::Null,
                    &mut Shell::new(&mut events),
                    &Rectangle::with_size(size),
                );
            }
            if revealed {
                assert!(
                    matches!(events.as_slice(), [HistoryEvent::OpenLink(target, 0)] if *target == address)
                );
            } else {
                assert!(
                    matches!(events.as_slice(), [HistoryEvent::RevealSpoilers(target)] if *target == address)
                );
            }
        }
    }
}
