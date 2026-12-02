use super::{
    controls::{Icon, icon_button},
    message::reply_preview,
};
use crate::app;
use crate::ui::theme::{appearance, metrics as m, typography as ty};
use iced::{
    Element, Fill,
    keyboard::{Key, key::Named},
    widget::{button, column, container, row, text, text_editor},
};

pub(in crate::ui) fn view(state: &app::State, inset: f32) -> Element<'_, app::Message> {
    let forward_selection = state.forward_selection();
    let editing = state.is_editing();
    let editing_pending = editing && state.mutation_pending();
    let ime_preedit = state.ime_preedit();
    let can_submit = state.composer_can_submit();
    let composer = text_editor(state.composer())
        .id(app::CHAT_COMPOSER_ID)
        .size(ty::MESSAGE_SIZE)
        .line_height(ty::MESSAGE_LINE_HEIGHT)
        .style(appearance::composer)
        .placeholder("Write a message")
        .padding(m::EDITOR_PADDING)
        .min_height(m::COMPOSER_MIN_HEIGHT)
        .max_height(m::COMPOSER_MAX_HEIGHT)
        .on_action(app::Message::ComposerAction)
        .key_binding(move |press| {
            if !matches!(press.status, text_editor::Status::Focused { .. }) {
                return None;
            }
            if press.modified_key == Key::Named(Named::Enter) && !ime_preedit {
                if press.modifiers.shift() {
                    Some(text_editor::Binding::Enter)
                } else if can_submit {
                    Some(text_editor::Binding::Custom(app::Message::Submit))
                } else {
                    None
                }
            } else if matches!(press.modified_key, Key::Named(Named::Escape | Named::Enter)) {
                None
            } else {
                text_editor::Binding::from_key_press(press)
            }
        });
    let mut conversation = column![];
    if let Some(error) = state.send_error() {
        conversation = conversation.push(text(error).style(appearance::error_text));
    }
    if let Some(selection) = forward_selection {
        if let Some(source) = state.forward_message() {
            conversation = conversation
                .push(text(format!("Forward message: {}", source.snippet())).size(ty::CAPTION));
        }
        let destination = selection.destination.and_then(|id| state.chat(id));
        let caption = if state.forward_pending() {
            "Forwarding…".to_owned()
        } else if let Some(chat) = destination {
            format!("Forward to {}", chat.title)
        } else {
            "Choose a destination in the chat list".to_owned()
        };
        conversation = conversation.push(
            row![
                text(caption).width(iced::Length::Fill),
                button("Forward").on_press_maybe(
                    destination
                        .filter(|chat| state.can_forward_to(chat.id))
                        .map(|_| app::Message::ConfirmForward)
                ),
                button("Cancel").on_press_maybe(
                    (!state.forward_pending()).then_some(app::Message::CancelForward)
                ),
            ]
            .align_y(iced::Alignment::Center)
            .spacing(m::GAP),
        );
    }
    if state.forward_pending() && forward_selection.is_none() {
        conversation = conversation.push(text("Forwarding…"));
    }
    if let Some(status) = state.forward_status() {
        conversation = conversation.push(text(status));
    }
    if state.delete_confirmation().is_none()
        && let Some(error) = state.message_action_error()
    {
        conversation = conversation.push(text(error).style(appearance::error_text));
    }
    if editing {
        conversation = conversation.push(
            row![
                text(if editing_pending {
                    "Saving changes…"
                } else {
                    "Editing message"
                })
                .width(Fill),
                icon_button(
                    Icon::Close,
                    "Cancel edit (Esc)",
                    36,
                    (!editing_pending).then_some(app::Message::CancelEdit),
                    appearance::toolbar_action
                ),
            ]
            .align_y(iced::Alignment::Center)
            .spacing(m::GAP),
        );
    } else if let Some(original) = state.reply_message() {
        let snippet = original.snippet();
        conversation = conversation.push(
            row![
                reply_preview(Some(&original.sender_name), snippet.into_string(), Fill),
                icon_button(
                    Icon::Close,
                    "Cancel reply (Esc)",
                    36,
                    Some(app::Message::CancelReply),
                    appearance::toolbar_action
                ),
            ]
            .align_y(iced::Alignment::Center)
            .spacing(m::GAP),
        );
    }
    if state.open_chat_can_send_text() || state.is_editing() {
        conversation = conversation.push(
            row![
                icon_button(
                    Icon::Emoji,
                    "Emoji",
                    40,
                    state.emoji_available().then_some(app::Message::ToggleEmoji),
                    if state.emoji_picker().is_some() {
                        appearance::active_toolbar_action
                    } else {
                        appearance::toolbar_action
                    }
                ),
                composer,
                icon_button(
                    if editing { Icon::Save } else { Icon::Send },
                    if editing {
                        "Save changes (Enter)"
                    } else {
                        "Send (Enter)"
                    },
                    40,
                    can_submit.then_some(app::Message::Submit),
                    appearance::primary_action
                ),
            ]
            .spacing(m::GAP)
            .align_y(iced::alignment::Vertical::Bottom),
        );
    }
    let content = container(conversation.spacing(m::GAP))
        .style(appearance::surface)
        .padding(
            iced::Padding::new(f32::from(m::COMPOSER_PADDING))
                .left(inset)
                .right(inset),
        )
        .width(Fill)
        .into();
    super::surface_edge(content, true)
}
