use super::{
    controls::{Icon, icon_button},
    message::reply_preview,
};
use crate::app;
use crate::ui::theme::{appearance, metrics as m, typography as ty};
use iced::{
    Element, Fill,
    keyboard::{Key, key::Named},
    widget::{button, column, container, row, scrollable, text, text_editor},
};

pub(in crate::ui) fn view(state: &app::State, inset: f32) -> Element<'_, app::Message> {
    let forward_selection = state.forward_selection();
    let editing = state.is_editing();
    let editing_pending = editing && state.mutation_pending();
    let ime_preedit = state.ime_preedit();
    let can_submit = state.composer_can_submit();
    let can_paste_attachments = state.can_paste_attachments();
    let attachments = state.attachments();
    let composer = text_editor(state.composer())
        .id(app::CHAT_COMPOSER_ID)
        .size(ty::MESSAGE_SIZE)
        .line_height(ty::MESSAGE_LINE_HEIGHT)
        .style(appearance::composer)
        .placeholder(if editing || attachments.is_empty() {
            "Write a message"
        } else {
            "Add a caption"
        })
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
                match text_editor::Binding::from_key_press(press) {
                    Some(text_editor::Binding::Paste) if can_paste_attachments && !ime_preedit => {
                        Some(text_editor::Binding::Custom(
                            app::Message::PasteIntoComposer,
                        ))
                    }
                    binding => binding,
                }
            }
        });
    let mut conversation = column![];
    if state.attachment_review().is_none()
        && let Some(error) = state.send_error()
    {
        conversation = conversation.push(text(error).style(appearance::error_text));
    }
    if state.attachments_preparing() && state.attachment_review().is_none() {
        conversation = conversation.push(text("Preparing image preview…").size(ty::CAPTION));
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
    if state.can_restore_draft() {
        conversation = conversation.push(
            iced::widget::button("Restore unsent text")
                .style(appearance::toolbar_action)
                .on_press(app::Message::RestoreDraft),
        );
    }
    if state.draft_save_failed() {
        conversation = conversation
            .push(text("Couldn't save the draft locally.").style(appearance::error_text));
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
    if !editing && !attachments.is_empty() && state.attachment_review().is_none() {
        let files = column(attachments.iter().enumerate().map(|(index, attachment)| {
            row![
                text(attachment.name())
                    .size(ty::CAPTION)
                    .wrapping(iced::widget::text::Wrapping::None)
                    .width(Fill),
                icon_button(
                    Icon::Close,
                    "Remove attachment",
                    28,
                    Some(app::Message::RemoveAttachment(index)),
                    appearance::toolbar_action,
                ),
            ]
            .align_y(iced::Alignment::Center)
            .spacing(m::GAP)
            .into()
        }));
        conversation = conversation.push(container(scrollable(files)).max_height(112));
    }
    if let Some(voice) = state.voice_capture_status() {
        use app::VoiceStatus;
        let (seconds, label, action) = match voice {
            VoiceStatus::Recording {
                seconds,
                stopping: false,
            } => (seconds, "Stop", Some(app::Message::FinishVoiceCapture)),
            VoiceStatus::Recording {
                seconds,
                stopping: true,
            } => (seconds, "Finishing…", None),
            VoiceStatus::Ready(seconds) => {
                (seconds, "Listen", Some(app::Message::PlayVoiceCapture))
            }
            VoiceStatus::Preview(seconds) => (
                seconds,
                "Stop playback",
                Some(app::Message::PlayVoiceCapture),
            ),
            VoiceStatus::Sending(seconds) => (seconds, "Sending…", None),
        };
        let cancel =
            (!matches!(voice, VoiceStatus::Sending(_))).then_some(app::Message::CancelVoiceCapture);
        let send = matches!(voice, VoiceStatus::Ready(_)).then_some(app::Message::SendVoiceCapture);
        conversation = conversation.push(
            row![
                text(format!("Voice · {}:{:02}", seconds / 60, seconds % 60)).width(Fill),
                button(label)
                    .style(appearance::toolbar_action)
                    .on_press_maybe(action),
                button("Cancel")
                    .style(appearance::toolbar_action)
                    .on_press_maybe(cancel),
                button("Send voice")
                    .style(appearance::primary_action)
                    .on_press_maybe(send),
            ]
            .align_y(iced::Alignment::Center)
            .spacing(m::GAP),
        );
    }
    if state.composer_visible() {
        let mut controls = row![icon_button(
            Icon::Emoji,
            "Emoji",
            40,
            state.emoji_available().then_some(app::Message::ToggleEmoji),
            if state.emoji_picker().is_some() {
                appearance::active_toolbar_action
            } else {
                appearance::toolbar_action
            }
        ),];
        if state.attachment_button_visible() {
            controls = controls.push(icon_button(
                Icon::Attach,
                "Attach files",
                40,
                state
                    .can_choose_attachments()
                    .then_some(app::Message::ChooseAttachments),
                appearance::toolbar_action,
            ));
        }
        if state.can_record_voice() && !can_submit {
            controls = controls.push(icon_button(
                Icon::Microphone,
                "Record voice message",
                40,
                Some(app::Message::StartVoiceCapture),
                appearance::toolbar_action,
            ));
        }
        conversation = conversation.push(
            controls
                .push(composer)
                .push(icon_button(
                    if editing { Icon::Save } else { Icon::Send },
                    if editing {
                        "Save changes (Enter)"
                    } else {
                        "Send (Enter)"
                    },
                    40,
                    can_submit.then_some(app::Message::Submit),
                    appearance::primary_action,
                ))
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
