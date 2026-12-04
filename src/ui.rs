// Iced window and user interface.

mod components;
mod theme;
#[cfg(any(test, feature = "native-perf"))]
mod visual;
#[cfg(feature = "native-perf")]
pub(crate) use visual::run_perf_fixture;

use crate::{app, config::ColorScheme, domain::AuthorizationState, tg::Adapter};
use components::{
    composer,
    controls::{Divider, disable_interaction, focus_button},
    emoji, history, overlay, sidebar,
};
use iced::{
    Element, Fill,
    widget::{
        button, column, container, mouse_area, opaque, pin, responsive, row, scrollable, space,
        stack, text, text_input,
    },
    window,
};
use theme::metrics as m;

/// Runs the application window.
pub(crate) fn run(
    backend: Adapter,
    scheme: ColorScheme,
    draft_store: app::DraftStore,
    voice_shutdown: tokio::sync::mpsc::UnboundedSender<app::VoiceWorkerDone>,
) -> iced::Result {
    run_window(
        move || {
            app::boot_with_drafts(
                backend.clone(),
                scheme,
                draft_store.clone(),
                voice_shutdown.clone(),
            )
        },
        app::update,
        "Ticed",
        1.0,
    )
}

fn run_window(
    boot: impl Fn() -> (app::State, iced::Task<app::Message>) + 'static,
    update: impl Fn(&mut app::State, app::Message) -> iced::Task<app::Message> + 'static,
    title: &'static str,
    scale: f32,
) -> iced::Result {
    iced::application(boot, update, view)
        .title(move |_: &app::State| title.to_owned())
        .window(window::Settings {
            size: m::WINDOW_SIZE,
            min_size: Some(m::MIN_WINDOW_SIZE),
            exit_on_close_request: false,
            ..window::Settings::default()
        })
        .subscription(app::subscription)
        .theme(|state: &app::State| theme::iced_theme(state.color_scheme()))
        .default_font(theme::typography::BODY_FONT)
        .scale_factor(move |_| scale)
        .run()
}

fn workspace(state: &app::State) -> Element<'_, app::Message> {
    let open_chat = state.open_chat_id().and_then(|id| state.chat(id));
    let modal = state.pinned_messages().list_open
        || state.chat_menu().is_some()
        || state.peer_panel().is_some()
        || state.attachment_review().is_some()
        || state.media_viewer().is_some()
        || state.delete_confirmation().is_some()
        || state.message_menu().is_some()
        || state.account_menu();
    let main = responsive(move |available| {
        let (sidebar_width, dock) = workspace_columns(state, available.width);
        let chat_width = available.width
            - sidebar_width
            - m::PANE_DIVIDER as f32
            - if dock { 301.0 } else { 0.0 };
        let inset = m::lane_inset(chat_width);
        let mut conversation = column![components::chat_header(state, open_chat, inset)];
        if let Some(pin) = &state.pinned_messages().banner {
            conversation = conversation.push(overlay::pinned_banner(pin));
        }
        conversation = conversation.push(history::view(state, open_chat));
        if let Some(error) = &state.pinned_messages().error {
            conversation =
                conversation.push(text(error).size(13).style(theme::appearance::error_text));
        }
        if let Some(error) = state.link_error() {
            conversation = conversation.push(
                row![
                    text(error).style(theme::appearance::error_text).width(Fill),
                    button("Dismiss").on_press(app::Message::DismissLinkError)
                ]
                .spacing(m::GAP_TINY)
                .padding(m::ACTION_PADDING),
            );
        }
        if let Some(error) = state.reaction_error() {
            conversation =
                conversation.push(text(error).size(13).style(theme::appearance::error_text));
        }
        if state.composer_visible() || state.forward_selection().is_some() {
            conversation = conversation.push(composer::view(state, inset));
        } else if state.open_chat_id().is_some() {
            conversation = conversation.push(
                container(
                    text(if state.text_permission_known() {
                        "Read-only"
                    } else {
                        "Checking message permissions…"
                    })
                    .size(13)
                    .style(theme::appearance::muted_text),
                )
                .width(Fill)
                .height(56)
                .align_y(iced::Alignment::Center)
                .padding(iced::Padding::ZERO.horizontal(inset))
                .style(theme::appearance::surface),
            );
        }
        let mut panes = row![
            sidebar::view(state, sidebar_width),
            Element::new(Divider {
                dragging: state.sidebar_dragging(),
                sidebar_width,
                dock,
            }),
            conversation.width(Fill).height(Fill),
        ]
        .width(Fill)
        .height(Fill);
        if dock {
            panes = panes
                .push(iced::widget::rule::vertical(1).style(theme::appearance::divider))
                .push(emoji::view(state, 300.0, available.height));
        }
        disable_interaction(
            panes.into(),
            modal || (state.emoji_picker().is_some() && !dock),
        )
    });
    let mut layers = stack![main].width(Fill).height(Fill);
    if state.pinned_messages().list_open {
        layers = layers.push(overlay::pinned_page(state.pinned_messages()));
    } else if let Some(panel) = state.peer_panel() {
        layers = layers.push(overlay::peer_panel(
            state,
            panel,
            open_chat.map(|chat| chat.id),
        ));
    } else if let Some(review) = state.attachment_review() {
        layers = layers.push(overlay::attachment_review(state, review));
    } else if let Some(viewer) = state.media_viewer() {
        layers = layers.push(overlay::media_viewer(
            viewer,
            state.media_viewer_image(viewer),
        ));
    } else if let Some(confirmation) = state.delete_confirmation() {
        layers = layers
            .push(opaque(
                mouse_area(space().width(Fill).height(Fill)).on_press(app::Message::CancelDelete),
            ))
            .push(overlay::delete_confirmation(
                confirmation,
                state.referenceable_message(confirmation.message_id),
                state.mutation_pending(),
                state.message_action_error(),
            ));
    } else if let Some(menu) = state.message_menu() {
        layers = layers
            .push(
                mouse_area(space().width(Fill).height(Fill))
                    .on_press(app::Message::DismissMessageMenu),
            )
            .push(overlay::message_menu(state, menu));
    } else if let Some((menu, chat)) = state.chat_menu() {
        layers = layers
            .push(
                mouse_area(space().width(Fill).height(Fill))
                    .on_press(app::Message::CloseChatMenu)
                    .on_right_press(app::Message::CloseChatMenu),
            )
            .push(overlay::chat_menu(
                menu,
                chat,
                state.chat_action_pending(),
                state.chat_is_muted(chat),
            ));
    } else if state.account_menu() {
        layers = layers
            .push(opaque(
                mouse_area(space().width(Fill).height(Fill))
                    .on_press(app::Message::CloseAccountMenu),
            ))
            .push(account_menu(state));
    } else if state.emoji_picker().is_some() {
        layers = layers.push(responsive(move |available| {
            let (sidebar, dock) = workspace_columns(state, available.width);
            if dock {
                return space().into();
            }
            let width = 320.0_f32.min(available.width - 16.0);
            let height = 380.0_f32.min(available.height - 66.0);
            let chat_width = available.width - sidebar - 1.0;
            let x = (sidebar + 1.0 + m::lane_inset(chat_width))
                .clamp(8.0, available.width - width - 8.0);
            let y = available.height - 54.0 - height;
            stack![
                opaque(
                    mouse_area(space().width(Fill).height(Fill)).on_press(app::Message::CloseEmoji)
                ),
                pin(opaque(emoji::view(state, width, height))).position(iced::Point::new(x, y)),
            ]
            .width(Fill)
            .height(Fill)
            .into()
        }));
    }
    layers.into()
}

fn workspace_columns(state: &app::State, width: f32) -> (f32, bool) {
    let sidebar = m::preferred_sidebar_width(width, state.sidebar_preferred());
    if state.emoji_picker().is_none() || width < 1280.0 {
        return (sidebar, false);
    }
    let dock_limit = width - 902.0;
    match state.sidebar_drag_dock() {
        Some(true) => (sidebar.min(dock_limit), true),
        Some(false) => (sidebar, false),
        None => (sidebar, sidebar <= dock_limit),
    }
}

fn account_menu(state: &app::State) -> Element<'_, app::Message> {
    let motion = if state.reduce_motion() {
        "✓  Reduce motion"
    } else {
        "Reduce motion"
    };
    let pending = state.logout_pending();
    let menu = column![
        focus_button(
            theme_button(state.color_scheme()).width(Fill),
            Some(app::Message::ToggleTheme),
            None
        ),
        focus_button(
            button(motion)
                .width(Fill)
                .padding(m::ACTION_PADDING)
                .style(theme::appearance::toolbar_action),
            Some(app::Message::ToggleReduceMotion),
            None
        ),
        focus_button(
            button(if pending { "Logging out…" } else { "Log out" })
                .width(Fill)
                .padding(m::ACTION_PADDING)
                .style(theme::appearance::toolbar_action),
            (!pending).then_some(app::Message::LogOut),
            None
        ),
    ];
    container(opaque(
        container(menu)
            .width(196)
            .padding(6)
            .style(theme::appearance::popup),
    ))
    .padding(iced::Padding::ZERO.top(50).left(12))
    .into()
}

fn view(state: &app::State) -> Element<'_, app::Message> {
    if state.authorization_state() == Some(AuthorizationState::Ready) {
        return workspace(state);
    }
    let mut content = column![
        text("Sign in to Telegram")
            .size(22)
            .font(theme::typography::HEADING_FONT)
    ]
    .padding(m::SIGN_IN_PADDING)
    .spacing(m::GAP_SECTION);

    let pending = state.authorization_pending();
    let input = match state.authorization_state() {
        Some(AuthorizationState::WaitPhoneNumber) => Some((
            "Enter your phone number with country code",
            "+123456789",
            state.phone(),
            app::Message::PhoneChanged as fn(String) -> app::Message,
            app::Message::SubmitPhone,
            false,
        )),
        Some(AuthorizationState::WaitCode) => Some((
            "Enter the login code sent by Telegram",
            "Login code",
            state.code(),
            app::Message::CodeChanged as fn(String) -> app::Message,
            app::Message::SubmitCode,
            false,
        )),
        Some(AuthorizationState::WaitPassword) => Some((
            "Enter your two-step verification password",
            "Password",
            state.password(),
            app::Message::PasswordChanged as fn(String) -> app::Message,
            app::Message::SubmitPassword,
            true,
        )),
        _ => None,
    };
    if let Some((label, placeholder, value, change, submit, secure)) = input {
        let submit = (!pending && !value.trim().is_empty()).then_some(submit);
        let mut field = text_input(placeholder, value)
            .size(15)
            .padding([10, 12])
            .style(theme::appearance::search)
            .secure(secure)
            .on_input_maybe((!pending).then_some(change))
            .on_submit_maybe(submit.clone());
        field = field.id("authorization");
        content = content.push(text(label)).push(field).push(focus_button(
            button(if pending { "Checking…" } else { "Continue" })
                .height(40)
                .width(Fill)
                .style(theme::appearance::primary_action),
            submit,
            None,
        ));
    } else {
        content = content.push(match state.authorization_state() {
            Some(AuthorizationState::WaitRegistration) => {
                text("Account registration is not supported yet.")
            }
            Some(AuthorizationState::WaitTdlibParameters) => text("Initializing Telegram…"),
            Some(AuthorizationState::Closed) => text("Telegram connection closed"),
            Some(stage) => text(format!("Connecting to Telegram · {}", stage.as_str())),
            None => text("Connecting to Telegram…"),
        });
    }

    if let Some(error) = state.authorization_error() {
        content = content.push(text(error).style(theme::appearance::error_text));
    }

    iced::widget::center(scrollable(
        container(content.push(theme_button(state.color_scheme())))
            .width(380)
            .style(theme::appearance::popup),
    ))
    .style(theme::appearance::conversation)
    .into()
}

fn theme_button<'a>(scheme: ColorScheme) -> iced::widget::Button<'a, app::Message> {
    button(match scheme {
        ColorScheme::Light => "Dark theme",
        ColorScheme::Dark => "Light theme",
    })
    .style(theme::appearance::toolbar_action)
    .padding(m::ACTION_PADDING)
    .on_press(app::Message::ToggleTheme)
}
