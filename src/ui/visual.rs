#[cfg(test)]
use std::{
    fs::{File, create_dir_all},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    time::Instant,
};

#[cfg(test)]
use iced::{
    Event, Rectangle, Renderer, Size,
    advanced::{
        Layout, Shell, clipboard,
        layout::Limits,
        renderer::{Headless, Style},
        widget::{
            Tree,
            operation::scrollable::{RelativeOffset, snap_to},
        },
    },
    mouse, window,
};

use crate::{
    app,
    config::ColorScheme,
    domain::{
        ChatMessage, ChatSummary, Document, MediaFormat, MediaKind, MediaPixels, MediaPreview,
        MediaSource, MediaViewSource, MessagePreview, MessageReply, TextRun, TextStyle,
    },
};

#[cfg(test)]
use super::{m, theme, view};

#[cfg(test)]
const WIDE_SIZE: Size = Size::new(1920.0, 1024.0);

#[test]
fn workspace_fits_supported_sizes_and_keeps_history_and_composer_visible() {
    let mut state = fixture(ColorScheme::Light);
    drop(app::update(&mut state, app::Message::ToggleTheme));
    assert!(matches!(state.color_scheme(), ColorScheme::Dark));

    let outgoing_index = state
        .messages()
        .iter()
        .rposition(|message| message.is_outgoing)
        .expect("fixture contains outgoing messages");
    let renderer = renderer();
    let mut element = view(&state);
    let mut tree = Tree::new(&element);
    for size in [
        m::WINDOW_SIZE,
        m::MIN_WINDOW_SIZE,
        Size::new(1440.0, 900.0),
        WIDE_SIZE,
    ] {
        let node =
            element
                .as_widget_mut()
                .layout(&mut tree, &renderer, &Limits::new(Size::ZERO, size));
        let layout = Layout::new(&node);
        let panes = layout.child(0).child(0);
        let sidebar = panes.child(0).bounds();
        let conversation = panes.child(2);
        let header = conversation.child(0).bounds();
        let history = conversation.child(1).bounds();
        let composer = conversation.child(2).bounds();
        assert_eq!(layout.bounds().size(), size);
        assert_eq!(sidebar.width, m::sidebar_width(size.width));
        assert!(sidebar.x + sidebar.width <= header.x);
        assert_eq!(header.y + header.height, history.y);
        assert_eq!(history.y + history.height, composer.y);
        assert!(history.height > 0.0 && composer.height > 0.0);
        let scrollable = conversation.child(1).child(0);
        let messages = scrollable.child(0);
        let rendered = messages.children().len() - 2;
        let first = state.messages().len() - rendered;
        let outgoing = messages.child(1 + outgoing_index - first).child(0).bounds();
        let short_bubble = messages.child(rendered).child(0).bounds();
        assert!((31.0..=34.0).contains(&short_bubble.height));
        assert_eq!(
            outgoing.x + outgoing.width + m::lane_inset(history.width),
            history.x + history.width,
            "outgoing={outgoing:?} history={history:?} content={:?} scroll={:?} row={:?}",
            messages.bounds(),
            scrollable.bounds(),
            messages.child(1 + outgoing_index - first).bounds()
        );
        assert!(outgoing.width <= m::MESSAGE_MAX_WIDTH as f32);
        let scrollable = scrollable.bounds();
        assert_eq!(scrollable.y + scrollable.height, composer.y);
        if size == WIDE_SIZE {
            assert!(scrollable.y > history.y);
        }
        assert_eq!(composer.y + composer.height, size.height);
        assert_eq!(
            composer.x + composer.width,
            size.width,
            "composer={composer:?} history={history:?} header={header:?}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn control_v_routes_through_the_focused_composer() {
    use iced::{advanced::widget::operation::focusable, keyboard};

    let state = fixture(ColorScheme::Light);
    let renderer = renderer();
    let mut scene = view(&state);
    let mut tree = Tree::new(&scene);
    let node = scene.as_widget_mut().layout(
        &mut tree,
        &renderer,
        &Limits::new(Size::ZERO, m::WINDOW_SIZE),
    );
    let layout = Layout::new(&node);
    scene.as_widget_mut().operate(
        &mut tree,
        layout,
        &renderer,
        &mut focusable::focus(app::CHAT_COMPOSER_ID.into()),
    );
    for character in ["v", "м"] {
        let key = Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Character(character.into()),
            modified_key: keyboard::Key::Character(character.into()),
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyV),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::CTRL,
            text: None,
            repeat: false,
        });
        let mut messages = Vec::new();
        scene.as_widget_mut().update(
            &mut tree,
            &key,
            layout,
            mouse::Cursor::Unavailable,
            &renderer,
            &mut clipboard::Null,
            &mut Shell::new(&mut messages),
            &Rectangle::with_size(m::WINDOW_SIZE),
        );
        assert!(
            messages
                .iter()
                .any(|message| matches!(message, app::Message::PasteIntoComposer))
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn full_attachment_list_keeps_the_history_and_send_controls_in_view() {
    let mut state = fixture(ColorScheme::Light);
    drop(app::update(&mut state, app::Message::ChooseAttachments));
    drop(app::update(
        &mut state,
        app::Message::AttachmentsChosen(Ok((1..=8)
            .map(|index| format!("/tmp/report-{index}.pdf"))
            .collect())),
    ));
    assert_eq!(state.attachments().len(), 8);
    assert!(state.composer_can_submit());

    let mut scene = view(&state);
    let mut tree = Tree::new(&scene);
    let node = scene.as_widget_mut().layout(
        &mut tree,
        &renderer(),
        &Limits::new(Size::ZERO, m::MIN_WINDOW_SIZE),
    );
    let conversation = Layout::new(&node).child(0).child(0).child(2);
    let history = conversation.child(1).bounds();
    let composer = conversation.child(2).child(0).child(0);
    let attachment_list = composer.child(0).bounds();
    let controls = composer.child(1).bounds();
    assert!(history.height > 0.0);
    assert!(attachment_list.height > 0.0 && attachment_list.height < 8.0 * 28.0);
    assert!(controls.height > 0.0 && controls.y + controls.height <= m::MIN_WINDOW_SIZE.height);
}

#[test]
fn emoji_traps_background_click_and_docks_at_wide_size() {
    let mut state = media_fixture(ColorScheme::Light, false);
    drop(app::update(&mut state, app::Message::ToggleEmoji));
    let renderer = renderer();
    for (size, pane_count) in [(m::MIN_WINDOW_SIZE, 3), (WIDE_SIZE, 5)] {
        let mut scene = view(&state);
        let mut tree = Tree::new(&scene);
        let node =
            scene
                .as_widget_mut()
                .layout(&mut tree, &renderer, &Limits::new(Size::ZERO, size));
        let layout = Layout::new(&node);
        assert_eq!(layout.child(0).child(0).children().len(), pane_count);
        if pane_count == 3 {
            let mut events = Vec::new();
            for button in [mouse::Event::ButtonPressed, mouse::Event::ButtonReleased] {
                scene.as_widget_mut().update(
                    &mut tree,
                    &Event::Mouse(button(mouse::Button::Left)),
                    layout,
                    mouse::Cursor::Available(iced::Point::new(110.0, 151.0)),
                    &renderer,
                    &mut clipboard::Null,
                    &mut Shell::new(&mut events),
                    &Rectangle::with_size(size),
                );
            }
            assert!(matches!(events.as_slice(), [app::Message::CloseEmoji]));
        }
    }
}

#[test]
fn authorization_screens_follow_backend_events() {
    use crate::domain::{AuthorizationState, BackendEvent};

    let (mut state, _) = app::boot(crate::tg::Adapter::fixture(), ColorScheme::Light);
    let renderer = renderer();
    let limits = Limits::new(Size::ZERO, m::WINDOW_SIZE);
    let mut tree = Tree::empty();
    for (authorization, input, submit) in [
        (
            AuthorizationState::WaitPhoneNumber,
            app::Message::PhoneChanged("+10000000000".into()),
            app::Message::SubmitPhone,
        ),
        (
            AuthorizationState::WaitCode,
            app::Message::CodeChanged("00000".into()),
            app::Message::SubmitCode,
        ),
        (
            AuthorizationState::WaitPassword,
            app::Message::PasswordChanged("synthetic password".into()),
            app::Message::SubmitPassword,
        ),
    ] {
        drop(app::update(
            &mut state,
            app::Message::BackendEvent(BackendEvent::AuthorizationChanged(authorization)),
        ));
        drop(app::update(&mut state, input));
        let mut screen = view(&state);
        tree.diff(&screen);
        let node = screen.as_widget_mut().layout(&mut tree, &renderer, &limits);
        assert_eq!(
            Layout::new(&node)
                .child(0)
                .child(0)
                .child(0)
                .children()
                .len(),
            5
        );
        drop(screen);
        assert!(app::update(&mut state, submit).units() > 0);
    }
    drop(app::update(
        &mut state,
        app::Message::BackendEvent(BackendEvent::AuthorizationChanged(
            AuthorizationState::Ready,
        )),
    ));
    assert_eq!(state.authorization_state(), Some(AuthorizationState::Ready));
    assert!(state.phone().is_empty() && state.code().is_empty() && state.password().is_empty());
}

#[test]
fn forwarding_can_select_a_destination_and_finish() {
    let mut state = fixture(ColorScheme::Light);
    drop(app::update(&mut state, app::Message::StartForward(3)));
    drop(app::update(
        &mut state,
        app::Message::SelectForwardDestination(2),
    ));
    assert_eq!(state.forward_selection().unwrap().destination, Some(2));
    assert!(app::update(&mut state, app::Message::ConfirmForward).units() > 0);
    assert!(state.forward_pending());
    drop(app::update(
        &mut state,
        app::Message::BackendEvent(crate::domain::BackendEvent::ForwardFinished {
            result: Ok(()),
            discarded_message: None,
        }),
    ));
    assert!(!state.forward_pending());
    assert!(state.forward_selection().is_none());
}

#[test]
#[ignore = "writes screenshot artifacts to UI_BASELINE_DIR"]
fn capture_visual_baseline() {
    let directory =
        PathBuf::from(std::env::var_os("UI_BASELINE_DIR").expect("set UI_BASELINE_DIR"));
    create_dir_all(&directory).unwrap();
    for (label, scheme) in [("light", ColorScheme::Light), ("dark", ColorScheme::Dark)] {
        let state = fixture(scheme);
        for (variant, size) in [
            ("default", m::WINDOW_SIZE),
            ("minimum", m::MIN_WINDOW_SIZE),
            ("1440", Size::new(1440.0, 900.0)),
            ("wide", WIDE_SIZE),
        ] {
            let path = directory.join(format!("{label}-{variant}.ppm"));
            capture(&path, &state, size, 1.0).unwrap();
        }
        #[cfg(target_os = "linux")]
        {
            let mut state = fixture(scheme);
            app::visual_attachment_review(&mut state, &mountain_photo(true));
            capture(
                &directory.join(format!("{label}-attachment-minimum.ppm")),
                &state,
                m::MIN_WINDOW_SIZE,
                1.0,
            )
            .unwrap();
        }
        let mut media = media_fixture(scheme, false);
        for (variant, size, scale) in [
            ("media-default", m::WINDOW_SIZE, 1.0),
            ("media-wide", WIDE_SIZE, 1.0),
            ("media-minimum-150", m::MIN_WINDOW_SIZE, 1.5),
        ] {
            capture(
                &directory.join(format!("{label}-{variant}.ppm")),
                &media,
                size,
                scale,
            )
            .unwrap();
        }
        let address = crate::domain::MessageAddress {
            chat_id: 1,
            message_id: media.messages().last().expect("document row").id,
        };
        for (variant, failed) in [("document-transfer", false), ("document-failure", true)] {
            drop(app::visual_document_progress(&mut media, address, failed));
            capture(
                &directory.join(format!("{label}-{variant}.ppm")),
                &media,
                m::WINDOW_SIZE,
                1.0,
            )
            .unwrap();
        }
        drop(app::update(&mut media, app::Message::ToggleReduceMotion));
        drop(app::update(&mut media, app::Message::ToggleEmoji));
        for (variant, size, scale) in [
            ("emoji-popup", m::WINDOW_SIZE, 1.0),
            ("emoji-dock", WIDE_SIZE, 1.0),
            ("emoji-popup-150", m::MIN_WINDOW_SIZE, 1.5),
        ] {
            capture(
                &directory.join(format!("{label}-{variant}.ppm")),
                &media,
                size,
                scale,
            )
            .unwrap();
        }
    }
}

#[cfg(test)]
fn renderer() -> Renderer {
    Renderer::new(
        theme::typography::BODY_FONT,
        iced::Settings::default().default_text_size,
    )
}

#[cfg(test)]
fn capture(path: &Path, state: &app::State, size: Size, scale: f32) -> std::io::Result<()> {
    let theme = theme::iced_theme(state.color_scheme());
    let mut renderer = renderer();
    let mut element = view(state);
    let mut tree = Tree::new(&element);
    let node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &Limits::new(Size::ZERO, size));
    let layout = Layout::new(&node);
    let viewport = Rectangle::with_size(size);
    element.as_widget_mut().operate(
        &mut tree,
        layout,
        &renderer,
        &mut snap_to(
            app::CHAT_HISTORY_SCROLL_ID.into(),
            RelativeOffset::END.into(),
        ),
    );
    // iced resolves visual states on a redraw event before painting.
    element.as_widget_mut().update(
        &mut tree,
        &Event::Window(window::Event::RedrawRequested(Instant::now())),
        layout,
        mouse::Cursor::Unavailable,
        &renderer,
        &mut clipboard::Null,
        &mut Shell::new(&mut Vec::new()),
        &viewport,
    );
    element.as_widget().draw(
        &tree,
        &mut renderer,
        &theme,
        &Style {
            text_color: theme.palette().text,
        },
        layout,
        mouse::Cursor::Unavailable,
        &viewport,
    );
    let physical = Size::new(
        (size.width * scale).round() as u32,
        (size.height * scale).round() as u32,
    );
    let pixels = renderer.screenshot(physical, scale, theme.palette().background);
    assert_eq!(
        pixels.len(),
        physical.width as usize * physical.height as usize * 4
    );

    let mut file = BufWriter::new(File::create(path)?);
    write!(file, "P6\n{} {}\n255\n", physical.width, physical.height)?;
    for pixel in pixels.as_chunks::<4>().0 {
        file.write_all(&pixel[..3])?;
    }
    file.flush()
}

#[cfg(test)]
fn fixture(scheme: ColorScheme) -> app::State {
    let (chats, messages) = fixture_data();
    app::visual_fixture(scheme, chats, messages)
}

fn media_fixture(scheme: ColorScheme, long: bool) -> app::State {
    use crate::domain::{ChatKind, SenderId};
    let (mut chats, mut messages) = fixture_data();
    chats[0].unread_count = 4;
    chats[0].last_read_inbox_message_id = 7;
    chats[1].is_saved_messages = true;
    chats[2].kind = ChatKind::Group;
    chats[2].last_read_outbox_message_id = None;
    chats[3].title = "Мандрівки · العربية · 日本語".into();
    chats[3].last_message_preview = "Зустрінемось біля входу. До зустрічі 👩‍💻".into();
    if long {
        messages = repeated_messages(&messages, 75, false);
    }
    let next = messages.len() as i64 + 1;
    let today = 1_761_923_700;
    let mut multilingual = message(
        next,
        "Marta",
        "Привіт, Олено! العربية · 日本語 · Café · 👩‍💻",
        false,
    );
    multilingual.date = today - 86_400;
    multilingual.sender_id = Some(SenderId::User(17));
    let mut spoiler = message(next + 1, "Marta", "Маршрут · hidden trail", false);
    spoiler.date = today - 86_395;
    spoiler.text_runs = Box::new([
        TextRun {
            end: "Маршрут · ".len(),
            style: TextStyle::BOLD,
        },
        TextRun {
            end: spoiler.text.len(),
            style: TextStyle::SPOILER,
        },
    ]);
    let photo = |id, file_id, caption: &str, outgoing| {
        let mut entry = message(
            id,
            if outgoing { "You" } else { "Marta" },
            caption,
            outgoing,
        );
        entry.date = today + (id - next) as i32 * 40;
        entry.media = Some(MediaPreview {
            kind: MediaKind::Photo,
            width: 192,
            height: 256,
            hidden: false,
            caption_above: false,
            source: Some(photo_source(file_id)),
            video: None,
            viewer: Some(MediaViewSource::Photo { file_id: None }),
            document: None,
        });
        entry
    };
    let mut document = message(next + 5, "You", "", true);
    document.date = today + 280;
    document.media = Some(MediaPreview {
        kind: MediaKind::Document,
        width: 0,
        height: 0,
        hidden: false,
        caption_above: false,
        source: None,
        video: None,
        viewer: None,
        document: Some(Box::new(Document {
            file_id: Some(5501),
            name: "North ridge route.pdf".into(),
            size: Some(2_150_800),
        })),
    });
    let mut reaction = message(next + 2, "You", "☕️  🌿", true);
    reaction.date = today;
    messages.extend([
        multilingual,
        spoiler,
        reaction,
        photo(next + 3, 5401, "", false),
        photo(next + 4, 5402, "Near the footbridge", true),
        document,
    ]);
    let mut state = app::visual_fixture(scheme, chats, messages);
    seed_photos(&mut state);
    state
}

fn photo_source(id: i32) -> MediaSource {
    MediaSource::Thumbnail {
        id,
        format: MediaFormat::Jpeg,
    }
}

fn seed_photos(state: &mut app::State) {
    for (id, sunset) in [(5401, false), (5402, true)] {
        app::visual_media_pixels(state, photo_source(id), mountain_photo(sunset));
    }
}

fn mountain_photo(sunset: bool) -> MediaPixels {
    let (width, height) = (192, 256);
    let horizon = if sunset { 102_i32 } else { 118 };
    let colors = if sunset {
        [[231, 158, 103], [129, 112, 136], [55, 87, 91]]
    } else {
        [[163, 204, 216], [97, 134, 129], [42, 78, 66]]
    };
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let x = x as i32;
            let y = y as i32;
            let peak = (x - 80).abs() * 2 / 3 + horizon - 54;
            let next = (x - 170).abs() / 3 + horizon + 20;
            let mut color = if y < peak {
                colors[0]
            } else if y < next {
                colors[1]
            } else {
                colors[2]
            };
            if y >= next + 36 && (x - (105 + (y - 150) / 3)).abs() < 3 + (y - next) / 8 {
                color = [147, 155, 135];
            }
            let grain = ((x * 17 + y * 13) % 11 - 5) as i16;
            for channel in color {
                rgba.push((channel as i16 + grain).clamp(0, 255) as u8);
            }
            let cx = x.min(191 - x);
            let cy = y.min(255 - y);
            let coverage = if cx < 10 && cy < 10 {
                (10.5 - (9.5 - cx as f32).hypot(9.5 - cy as f32)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            rgba.push((coverage * 255.0).round() as u8);
        }
    }
    MediaPixels {
        width,
        height,
        rgba: std::sync::Arc::new(rgba),
    }
}

fn fixture_data() -> (Vec<ChatSummary>, Vec<ChatMessage>) {
    let chats = [
        ("Weekend plans", "I’ll bring a map and a thermos.", 0),
        ("Studio notes", "Updated checklist for the afternoon", 3),
        ("Reading group", "The new chapter is ready.", 12),
        (
            "Local cycling routes and repairs",
            "Meet beside the east entrance.\nBring a spare tube.",
            1,
        ),
        ("Drafts", "No messages yet", 0),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (title, preview, unread_count))| ChatSummary {
        id: index as i64 + 1,
        is_saved_messages: false,
        kind: crate::domain::ChatKind::Private,
        title: title.into(),
        avatar_file_id: None,
        last_message_id: (index != 4).then_some(if index == 0 { 9 } else { 6 }),
        last_message_date: (index != 4).then_some(1_761_819_600),
        last_message_is_outgoing: index == 1,
        last_message_preview: preview.into(),
        unread_count,
        last_read_inbox_message_id: 6,
        last_read_outbox_message_id: Some(4),
        position: 10 - index as i64,
        is_pinned: false,
        is_archived: false,
        notifications: Default::default(),
        can_receive_forwards: true,
    })
    .collect();

    let mut messages = vec![
        message(
            1,
            "Marta",
            "Does Saturday morning work? We can take the trail along the river.",
            false,
        ),
        message(
            2,
            "You",
            "Yes, let’s meet at 09:30.\nI’ll meet you by the footbridge.",
            true,
        ),
        message(
            3,
            "Marta",
            "The marked trail stays open. Details: river trail map",
            false,
        ),
        message(4, "You", "I’ll bring a map and a thermos.", true),
        message(5, "Marta", "[Photo]", false),
        message(6, "You", "I’ll check the forecast in the morning.", true),
        message(7, "Marta", "Sounds good.", false),
        message(8, "Marta", "See you!", false),
        message(9, "Marta", "I’ll text you when I leave.", false),
    ];
    messages[2].text_runs = Box::new([
        TextRun {
            end: "The marked trail".len(),
            style: TextStyle::BOLD,
        },
        TextRun {
            end: "The marked trail stays open. Details: ".len(),
            style: TextStyle::default(),
        },
        TextRun {
            end: messages[2].text.len(),
            style: TextStyle::LINK,
        },
    ]);
    messages[3].reply = Some(Box::new(MessageReply {
        chat_id: 1,
        message_id: 1,
        quote: None,
        preview: Some(MessagePreview::from_text("Marta", &messages[0].text, &[])),
    }));
    messages[4].forwarded_from = Some("Trail notices".into());
    messages[4].is_text = false;
    messages[5].is_edited = true;
    (chats, messages)
}

fn message(id: i64, sender: &str, content: &str, outgoing: bool) -> ChatMessage {
    ChatMessage {
        id,
        date: 1_761_819_240 + id as i32 * 60,
        sender_name: sender.into(),
        sender_id: None,
        text: content.into(),
        links: Box::default(),
        text_runs: Box::default(),
        is_outgoing: outgoing,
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
        reactions: Box::default(),
        is_pinned: false,
    }
}
fn latin_only() -> bool {
    std::env::var_os("UI_PERF_LATIN_ONLY").is_some()
}

fn repeated_chats(template: &[ChatSummary]) -> Vec<ChatSummary> {
    (1..=50)
        .map(|id| {
            let mut chat = template[(id - 1) % template.len()].clone();
            chat.id = id as i64;
            chat
        })
        .collect()
}

fn repeated_messages(template: &[ChatMessage], count: i64, latin_only: bool) -> Vec<ChatMessage> {
    let long_line = if latin_only {
        "A long formatted line with English, Ellinika and CJK. "
    } else {
        "A long formatted line with English, Ελληνικά and 日本語. "
    };
    (1..=count)
        .map(|id| {
            let mut entry = template[(id - 1) as usize % template.len()].clone();
            entry.id = id;
            entry.date = 1_761_819_240 + id as i32 * 30;
            if id % 11 == 0 {
                entry.text = long_line.repeat(18);
                entry.text_runs = Box::new([TextRun {
                    end: entry.text.len(),
                    style: TextStyle::BOLD,
                }]);
            }
            entry
        })
        .collect()
}

#[cfg(feature = "native-perf")]
pub(crate) fn run_perf_fixture() -> iced::Result {
    use crate::domain::BackendEvent;
    use iced::Task;
    use std::sync::Arc;

    let (template_chats, template_messages) = fixture_data();
    let template_messages: Arc<[ChatMessage]> = template_messages.into();
    let startup_template = Arc::clone(&template_messages);
    let mut chats = repeated_chats(&template_chats);
    let latin_only = latin_only();
    const HISTORY_LENGTH: i64 = 250;
    for chat in &mut chats {
        chat.unread_count = 0;
        chat.last_message_id = Some(HISTORY_LENGTH);
    }

    if std::env::var_os("TG_UI_NATIVE_DEMO").is_some() {
        let scale = if std::env::var_os("TG_UI_DEMO_SCALE_150").is_some() {
            1.5
        } else {
            1.0
        };
        return super::run_window(
            || {
                let state = media_fixture(ColorScheme::Dark, true);
                tracing::debug!(target: "tg_desktop_rs::perf", event = "fixture_ready");
                (state, Task::none())
            },
            |state, message| match message {
                app::Message::OpenChat(chat_id) => {
                    let (_, template) = fixture_data();
                    let mut entries =
                        repeated_messages(&template, if chat_id == 2 { 5 } else { 75 }, false);
                    if chat_id == 3 {
                        for entry in &mut entries {
                            entry.sender_id = Some(crate::domain::SenderId::User(35));
                        }
                    }
                    drop(app::update(state, app::Message::OpenChat(chat_id)));
                    drop(app::update(
                        state,
                        app::Message::BackendEvent(BackendEvent::ChatSendPermissions {
                            chat_id,
                            permissions: crate::domain::SendPermissions {
                                text: true,
                                documents: true,
                                photos: true,
                                stickers: true,
                                voice: true,
                            },
                        }),
                    ));
                    app::visual_open_history(state, chat_id, entries, false)
                }
                message => app::visual_demo_update(state, message),
            },
            "Ticed visual fixture",
            scale,
        );
    }
    super::run_window(
        move || {
            let state = app::visual_fixture(
                ColorScheme::Light,
                chats.clone(),
                repeated_messages(&startup_template, HISTORY_LENGTH, latin_only),
            );
            tracing::debug!(target: "tg_desktop_rs::perf", event = "fixture_ready");
            (state, Task::none())
        },
        move |state, message| {
            let app::Message::OpenChat(chat_id) = message else {
                return app::update(state, message);
            };
            if state.open_chat_id() == Some(chat_id) {
                return Task::none();
            }
            drop(app::update(state, app::Message::OpenChat(chat_id)));
            app::visual_open_history(
                state,
                chat_id,
                repeated_messages(&template_messages, HISTORY_LENGTH, latin_only),
                false,
            )
        },
        "Ticed performance fixture",
        1.0,
    )
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "reports synthetic layout time and Linux RSS"]
fn measure_scrolling_at_scale() {
    use iced::advanced::Renderer as _;

    let message_count: i64 = std::env::var("UI_PERF_MESSAGES")
        .map_or(250, |count| count.parse().expect("valid message count"));
    let fixture = fixture(ColorScheme::Light);
    let mut chats = Vec::with_capacity(50);
    for index in 0..50 {
        let mut chat = fixture.chats()[index % fixture.chats().len()].clone();
        chat.id = index as i64 + 1;
        chats.push(chat);
    }
    let messages = (1..=message_count)
        .map(|id| {
            let mut entry =
                fixture.messages()[(id - 1) as usize % fixture.messages().len()].clone();
            entry.id = id;
            entry
        })
        .collect();
    let state = app::visual_fixture(ColorScheme::Light, chats, messages);
    let theme = theme::iced_theme(state.color_scheme());
    let mut renderer = renderer();
    let viewport = Rectangle::with_size(m::WINDOW_SIZE);
    let limits = Limits::new(Size::ZERO, m::WINDOW_SIZE);
    let mut tree = Tree::empty();
    let mut iterations = || {
        let mut element = view(&state);
        tree.diff(&element);
        let node = element
            .as_widget_mut()
            .layout(&mut tree, &renderer, &limits);
        renderer.reset(viewport);
        element.as_widget().draw(
            &tree,
            &mut renderer,
            &theme,
            &Style {
                text_color: theme.palette().text,
            },
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &viewport,
        );
    };
    for _ in 0..5 {
        iterations();
    }
    let start = Instant::now();
    for _ in 0..50 {
        iterations();
    }
    let layout_ms = start.elapsed().as_secs_f64() * 20.0;
    let physical = Size::new(m::WINDOW_SIZE.width as u32, m::WINDOW_SIZE.height as u32);
    let _pixels = renderer.screenshot(physical, 1.0, theme.palette().background);
    let proc_status = std::fs::read_to_string("/proc/self/status").unwrap();
    let rss = proc_status
        .lines()
        .find(|line| line.starts_with("VmRSS:"))
        .unwrap();
    println!("messages={message_count} layout_ms={layout_ms:.3} {rss}");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "reports synthetic UI timings and Linux process memory"]
fn measure_interactive_ui() {
    use crate::domain::{AuthorizationState, BackendEvent};
    use iced::{Point, advanced::Renderer as _, widget::text_editor};
    use std::{sync::Arc, time::Duration};

    let count: i64 = std::env::var("UI_PERF_MESSAGES")
        .map_or(250, |count| count.parse().expect("valid message count"));
    let scenario = std::env::var("UI_PERF_SCENARIO").unwrap_or_else(|_| "scroll".into());
    let (template_chats, template_messages) = fixture_data();
    let chats = repeated_chats(&template_chats);
    let latin_only = latin_only();
    let messages = || repeated_messages(&template_messages, count, latin_only);
    let mut older_page = if scenario == "typing-page" {
        template_messages
            .iter()
            .cycle()
            .take(50)
            .enumerate()
            .map(|(index, entry)| {
                let mut entry = entry.clone();
                entry.id = index as i64 - 50;
                entry.date = 1_761_819_240 - (50 - index as i32) * 30;
                entry
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let startup = Instant::now();
    let mut state = if scenario == "startup" {
        let (mut state, _) = app::boot(crate::tg::Adapter::fixture(), ColorScheme::Light);
        drop(app::update(
            &mut state,
            app::Message::BackendEvent(BackendEvent::AuthorizationChanged(
                AuthorizationState::WaitPhoneNumber,
            )),
        ));
        state
    } else {
        app::visual_fixture(ColorScheme::Light, chats, messages())
    };
    let mut renderer = renderer();
    let mut tree = Tree::empty();
    let mut size = m::WINDOW_SIZE;
    let mut timings = Vec::new();
    let mut max_history_children = 0;
    let mut relayouts = 0;
    let mut history_events = 0;
    let long_draft = Arc::new("A long draft containing several words.\n".repeat(100));
    let mut switch_pages =
        (0..55)
            .map(|_| messages())
            .take(if scenario == "switch" { 55 } else { 0 });
    let cpu_ticks = || {
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
        stat.rsplit_once(") ")
            .unwrap()
            .1
            .split_whitespace()
            .skip(11)
            .take(2)
            .map(|ticks| ticks.parse::<u64>().unwrap())
            .sum::<u64>()
    };
    let cpu_start = cpu_ticks();
    let warmup = if scenario == "startup" { 0 } else { 5 };
    let samples = if scenario == "startup" { 1 } else { 50 };

    for step in 0..warmup + samples {
        let frame_start = if scenario == "startup" {
            startup
        } else {
            Instant::now()
        };
        let mut event_work = Duration::ZERO;
        let mut layout_work = Duration::ZERO;

        let event_start = Instant::now();
        match scenario.as_str() {
            "scroll" | "startup" => {}
            "typing" | "typing-page" => {
                if scenario == "typing-page" && step == 25 {
                    app::visual_history_page(&mut state, std::mem::take(&mut older_page));
                }
                let edit = if step == 0 {
                    text_editor::Edit::Paste(Arc::clone(&long_draft))
                } else {
                    text_editor::Edit::Insert('x')
                };
                drop(app::update(
                    &mut state,
                    app::Message::ComposerAction(text_editor::Action::Edit(edit)),
                ));
            }
            "switch" => {
                let chat_id = if step % 2 == 0 { 2 } else { 1 };
                drop(app::update(&mut state, app::Message::OpenChat(chat_id)));
                drop(app::visual_open_history(
                    &mut state,
                    chat_id,
                    switch_pages.next().unwrap(),
                    false,
                ));
            }
            "resize" => {
                size = Size::new(900.0 + (step % 15) as f32 * 9.0, m::WINDOW_SIZE.height);
            }
            _ => panic!("unknown UI_PERF_SCENARIO: {scenario}"),
        }
        event_work += event_start.elapsed();

        let started = Instant::now();
        let mut element = view(&state);
        tree.diff(&element);
        let build_work = started.elapsed();

        let viewport = Rectangle::with_size(size);
        let limits = Limits::new(Size::ZERO, size);
        let started = Instant::now();
        let mut node = element
            .as_widget_mut()
            .layout(&mut tree, &renderer, &limits);
        layout_work += started.elapsed();
        let cursor = mouse::Cursor::Available(Point::new(size.width - 100.0, 300.0));
        let mut events = Vec::new();
        let mut shell = Shell::new(&mut events);
        if scenario == "scroll" {
            if step % 11 != 10 {
                let started = Instant::now();
                element.as_widget_mut().update(
                    &mut tree,
                    &Event::Mouse(mouse::Event::WheelScrolled {
                        delta: mouse::ScrollDelta::Pixels { x: 0.0, y: 70.0 },
                    }),
                    Layout::new(&node),
                    cursor,
                    &renderer,
                    &mut clipboard::Null,
                    &mut shell,
                    &viewport,
                );
                event_work += started.elapsed();
            } else {
                element.as_widget_mut().operate(
                    &mut tree,
                    Layout::new(&node),
                    &renderer,
                    &mut snap_to(
                        app::CHAT_HISTORY_SCROLL_ID.into(),
                        RelativeOffset::END.into(),
                    ),
                );
            }
        }
        for event in [0, 1] {
            if shell.is_layout_invalid() {
                let started = Instant::now();
                node = element
                    .as_widget_mut()
                    .layout(&mut tree, &renderer, &limits);
                layout_work += started.elapsed();
                if step >= warmup {
                    relayouts += 1;
                }
                shell = Shell::new(&mut events);
            }
            if event == 0 {
                let started = Instant::now();
                element.as_widget_mut().update(
                    &mut tree,
                    &Event::Window(window::Event::RedrawRequested(Instant::now())),
                    Layout::new(&node),
                    cursor,
                    &renderer,
                    &mut clipboard::Null,
                    &mut shell,
                    &viewport,
                );
                event_work += started.elapsed();
            }
        }
        let layout = Layout::new(&node);
        if scenario != "startup" && step >= warmup {
            max_history_children = max_history_children.max(
                layout
                    .child(0)
                    .child(0)
                    .child(2)
                    .child(1)
                    .child(0)
                    .child(0)
                    .children()
                    .len(),
            );
            history_events += events
                .iter()
                .filter(|event| matches!(event, app::Message::HistoryScrolled(_)))
                .count();
        }
        let theme = theme::iced_theme(state.color_scheme());
        let started = Instant::now();
        renderer.reset(viewport);
        element.as_widget().draw(
            &tree,
            &mut renderer,
            &theme,
            &Style {
                text_color: theme.palette().text,
            },
            layout,
            cursor,
            &viewport,
        );
        let draw_work = started.elapsed();
        let started = Instant::now();
        std::hint::black_box(renderer.screenshot(
            Size::new(size.width as u32, size.height as u32),
            1.0,
            theme.palette().background,
        ));
        let render_work = started.elapsed();
        if step >= warmup {
            timings.push([
                frame_start.elapsed(),
                event_work,
                build_work,
                layout_work,
                draw_work,
                render_work,
            ]);
        }
    }
    let total_cpu = cpu_ticks() - cpu_start;
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let rss = |field: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(field))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
    };
    print!(
        "scenario={scenario} messages={count} frames={samples} rows_with_spacers={max_history_children} layouts={} history_events={history_events} cpu_ticks={total_cpu} rss_kib={} peak_kib={}",
        samples + relayouts,
        rss("VmRSS:"),
        rss("VmHWM:")
    );
    for (index, label) in ["total", "events", "build_diff", "layout", "draw", "raster"]
        .into_iter()
        .enumerate()
    {
        let mut values = timings
            .iter()
            .map(|sample| sample[index])
            .collect::<Vec<_>>();
        values.sort_unstable();
        print!(
            " {label}_p50_ms={:.3} {label}_p95_ms={:.3}",
            values[samples / 2].as_secs_f64() * 1000.0,
            values[(samples * 95).div_ceil(100) - 1].as_secs_f64() * 1000.0
        );
    }
    println!();
}
