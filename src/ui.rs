// Iced window and user interface.

mod components;
mod theme;
#[cfg(any(test, feature = "native-perf"))]
mod visual;
#[cfg(feature = "native-perf")]
pub(crate) use visual::run_perf_fixture;

use crate::{app, config::ColorScheme, domain::AuthorizationState, tg::Adapter};
use components::{composer, controls::Divider, history, overlay, sidebar};
use iced::{
    Element, Fill,
    widget::{
        button, column, container, mouse_area, opaque, responsive, row, scrollable, space, stack,
        text, text_input,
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
            exit_on_close_request: false,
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
        let sidebar_width = m::preferred_sidebar_width(available.width, state.sidebar_preferred());
        let chat_width = available.width - sidebar_width - m::PANE_DIVIDER as f32;
        let inset = m::lane_inset(chat_width);
        let mut conversation = column![
            components::chat_header(state, open_chat, inset),
            history::view(state, open_chat),
        ];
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
        if state.open_chat_can_send_text() || state.is_editing() {
            conversation = conversation.push(composer::view(state, inset));
        }
        row![
            sidebar::view(state, sidebar_width),
            Element::new(Divider {
                dragging: state.sidebar_dragging(),
                sidebar_width
            }),
            conversation.width(Fill).height(Fill),
        ]
        .width(Fill)
        .height(Fill)
        .into()
    });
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
    } else if state.account_menu() {
        layers = layers
            .push(opaque(
                mouse_area(space().width(Fill).height(Fill))
                    .on_press(app::Message::CloseAccountMenu),
            ))
            .push(account_menu(state));
    }
    layers.into()
}

fn account_menu(state: &app::State) -> Element<'_, app::Message> {
    let motion = if state.reduce_motion() {
        "✓  Reduce motion"
    } else {
        "Reduce motion"
    };
    let pending = state.logout_pending();
    let menu = column![
        theme_button(state.color_scheme()).width(Fill),
        button(motion)
            .width(Fill)
            .padding(m::ACTION_PADDING)
            .style(theme::appearance::toolbar_action)
            .on_press(app::Message::ToggleReduceMotion),
        button(if pending { "Logging out…" } else { "Log out" })
            .width(Fill)
            .padding(m::ACTION_PADDING)
            .style(theme::appearance::toolbar_action)
            .on_press_maybe((!pending).then_some(app::Message::LogOut)),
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
    if state.closing_window() {
        return iced::widget::center(text("Closing Telegram…")).into();
    }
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

    match state.authorization_state() {
        Some(AuthorizationState::WaitPhoneNumber) => {
            content = content
                .push(text("Enter your phone number with country code"))
                .push(
                    text_input("+123456789", state.phone())
                        .size(15)
                        .padding([10, 12])
                        .style(theme::appearance::search)
                        .on_input(app::Message::PhoneChanged)
                        .on_submit(app::Message::SubmitPhone),
                )
                .push(
                    button("Continue")
                        .height(40)
                        .width(Fill)
                        .style(theme::appearance::primary_action)
                        .on_press(app::Message::SubmitPhone),
                );
        }
        Some(AuthorizationState::WaitCode) => {
            content = content
                .push(text("Enter the login code sent by Telegram"))
                .push(
                    text_input("Login code", state.code())
                        .size(15)
                        .padding([10, 12])
                        .style(theme::appearance::search)
                        .on_input(app::Message::CodeChanged)
                        .on_submit(app::Message::SubmitCode),
                )
                .push(
                    button("Continue")
                        .height(40)
                        .width(Fill)
                        .style(theme::appearance::primary_action)
                        .on_press(app::Message::SubmitCode),
                );
        }
        Some(AuthorizationState::WaitPassword) => {
            content = content
                .push(text("Enter your two-step verification password"))
                .push(
                    text_input("Password", state.password())
                        .size(15)
                        .padding([10, 12])
                        .style(theme::appearance::search)
                        .on_input(app::Message::PasswordChanged)
                        .secure(true)
                        .on_submit(app::Message::SubmitPassword),
                )
                .push(
                    button("Continue")
                        .height(40)
                        .width(Fill)
                        .style(theme::appearance::primary_action)
                        .on_press(app::Message::SubmitPassword),
                );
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
