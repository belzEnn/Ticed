// Iced window and user interface.

mod components;
mod theme;
#[cfg(any(test, feature = "native-perf"))]
mod visual;
#[cfg(feature = "native-perf")]
pub(crate) use visual::run_perf_fixture;

use crate::{
    app,
    config::ColorScheme,
    domain::{AuthorizationState, ConnectionState},
    tg::Adapter,
};
use components::{composer, history, overlay, sidebar};
use iced::{
    Element, Fill,
    widget::{
        button, column, container, mouse_area, opaque, responsive, row, rule, scrollable, space,
        stack, text, text_input,
    },
    window,
};
use theme::metrics as m;

/// Runs the application window.
pub fn run(backend: Adapter, scheme: ColorScheme) -> iced::Result {
    run_window(
        move || app::boot(backend.clone(), scheme),
        app::update,
        "tg-desktop-rs",
    )
}

fn run_window(
    boot: impl Fn() -> (app::State, iced::Task<app::Message>) + 'static,
    update: impl Fn(&mut app::State, app::Message) -> iced::Task<app::Message> + 'static,
    title: &'static str,
) -> iced::Result {
    iced::application(boot, update, view)
        .title(move |_: &app::State| title.to_owned())
        .window(window::Settings {
            size: m::WINDOW_SIZE,
            min_size: Some(m::MIN_WINDOW_SIZE),
            ..window::Settings::default()
        })
        .subscription(app::subscription)
        .theme(|state: &app::State| theme::iced_theme(state.color_scheme()))
        .default_font(theme::typography::BODY_FONT)
        .run()
}

fn workspace(state: &app::State) -> Element<'_, app::Message> {
    let open_chat = state.open_chat_id().and_then(|id| state.chat(id));
    let main = responsive(move |available| {
        let mut conversation = column![
            components::chat_header(state, open_chat),
            history::view(state, open_chat),
        ];
        if state.open_chat_can_send_text() || state.is_editing() {
            conversation = conversation.push(composer::view(state));
        }
        row![
            sidebar::view(state, m::sidebar_width(available.width)),
            rule::vertical(m::PANE_DIVIDER).style(theme::appearance::divider),
            conversation.width(Fill).height(Fill),
        ]
        .width(Fill)
        .height(Fill)
        .into()
    });
    let banner = match state.connection_state() {
        Some(ConnectionState::Offline) => Some("Waiting for network…"),
        Some(ConnectionState::Connecting) => Some("Connecting to Telegram…"),
        Some(ConnectionState::Updating) => Some("Updating messages…"),
        Some(ConnectionState::Online) | None => None,
    };
    let main: Element<'_, _> = if let Some(banner) = banner {
        column![
            container(text(banner))
                .center_x(Fill)
                .padding(m::GAP_INLINE as f32),
            main
        ]
        .width(Fill)
        .height(Fill)
        .into()
    } else {
        main.into()
    };
    let mut layers = stack![main].width(Fill).height(Fill);
    if let Some(viewer) = state.media_viewer() {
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
            .push(overlay::message_menu(
                menu,
                !state.is_editing(),
                !state.forward_pending(),
                !state.is_editing() && !state.mutation_pending(),
            ));
    }
    layers.into()
}

fn view(state: &app::State) -> Element<'_, app::Message> {
    if state.authorization_state() == Some(AuthorizationState::Ready) {
        return workspace(state);
    }
    let mut content = column![text("Sign in to Telegram")]
        .padding(m::SIGN_IN_PADDING)
        .spacing(m::GAP_SECTION);

    match state.authorization_state() {
        Some(AuthorizationState::WaitPhoneNumber) => {
            content = content
                .push(text("Enter your phone number with country code"))
                .push(
                    text_input("+123456789", state.phone())
                        .on_input(app::Message::PhoneChanged)
                        .on_submit(app::Message::SubmitPhone),
                )
                .push(button("Continue").on_press(app::Message::SubmitPhone));
        }
        Some(AuthorizationState::WaitCode) => {
            content = content
                .push(text("Enter the login code sent by Telegram"))
                .push(
                    text_input("Login code", state.code())
                        .on_input(app::Message::CodeChanged)
                        .on_submit(app::Message::SubmitCode),
                )
                .push(button("Continue").on_press(app::Message::SubmitCode));
        }
        Some(AuthorizationState::WaitPassword) => {
            content = content
                .push(text("Enter your two-step verification password"))
                .push(
                    text_input("Password", state.password())
                        .on_input(app::Message::PasswordChanged)
                        .secure(true)
                        .on_submit(app::Message::SubmitPassword),
                )
                .push(button("Continue").on_press(app::Message::SubmitPassword));
        }
        Some(AuthorizationState::WaitRegistration) => {
            content = content.push(text("Account registration is not supported yet."));
        }
        Some(AuthorizationState::WaitTdlibParameters) => {
            content = content.push(text(
                "Initializing Telegram. The login form will appear when ready.",
            ));
        }
        Some(AuthorizationState::Closed) => {
            content = content.push(text("Telegram connection closed"));
        }
        Some(state) => {
            content = content.push(text(format!("Connecting: {}", state.as_str())));
        }
        None => {
            content = content.push(text("Connecting to Telegram…"));
        }
    }

    if let Some(error) = state.authorization_error() {
        content = content.push(text(error).style(theme::appearance::error_text));
    }

    scrollable(content.push(theme_button(state.color_scheme()))).into()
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
