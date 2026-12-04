use super::controls::{Icon, focus_button, icon_button};
use crate::ui::theme::{appearance, metrics as m, typography as ty};
use crate::{
    app,
    domain::{ChatMessage, DeleteScope, MediaViewProgress, MessagePreview},
};
use iced::{
    Color, ContentFit, Element, Fill, Point, Size,
    keyboard::{Key, key::Named},
    widget::{
        button, center, checkbox, column, container, image, opaque, pin, progress_bar, responsive,
        row, scrollable, slider, space, stack, text, text_editor,
    },
};

pub(in crate::ui) fn peer_panel<'a>(
    state: &'a app::State,
    panel: &'a app::PeerPanel,
    chat_id: Option<i64>,
) -> Element<'a, app::Message> {
    responsive(move |bounds| {
        let close = icon_button(
            Icon::Close,
            "Close profile (Esc)",
            32,
            Some(app::Message::ClosePeerPanel),
            appearance::toolbar_action,
        );
        let mut body = column![
            row![
                text(if state.peer_panel_is_group() {
                    "Group information"
                } else {
                    "Profile"
                })
                .font(ty::HEADING_FONT)
                .width(Fill),
                close,
            ]
            .align_y(iced::Alignment::Center)
        ]
        .spacing(12);
        body = match panel.data.as_ref() {
            None => body.push(text("Loading information…")),
            Some(Err(error)) => body.push(text(*error).style(appearance::error_text)).push(
                button("Retry")
                    .style(appearance::toolbar_action)
                    .on_press_maybe(chat_id.map(app::Message::OpenPeerPanel)),
            ),
            Some(Ok(peer)) => {
                let mut identity = row![].spacing(14).align_y(iced::Alignment::Center);
                if let Some(handle) = peer.avatar_file_id.and_then(|id| state.peer_avatar(id)) {
                    identity = identity.push(image(handle.clone()).width(58).height(58));
                }
                let mut name = column![text(&peer.name).font(ty::HEADING_FONT).size(19)].spacing(4);
                if let Some(username) = &peer.username {
                    name = name.push(text(format!("@{username}")).style(appearance::muted_text));
                }
                let mut body = body.push(identity.push(name));
                if let Some(description) = &peer.description {
                    body = body.push(text(description));
                }
                if let Some(group) = &peer.group {
                    if let Some(count) = group.member_count {
                        body = body.push(text(if count == 1 {
                            "1 member".into()
                        } else {
                            format!("{count} members")
                        }));
                    }
                    if group.can_list_members {
                        body = body.push(group_members(panel));
                    } else {
                        body = body
                            .push(text("Member list unavailable").style(appearance::muted_text));
                    }
                }
                body
            }
        };
        stack![
            container(space()).width(Fill).height(Fill).style(|_| {
                container::Style::default().background(Color::BLACK.scale_alpha(0.4))
            }),
            center(opaque(
                container(scrollable(body))
                    .width(420.0_f32.min(bounds.width - 24.0))
                    .max_height(520.0_f32.min(bounds.height - 24.0))
                    .padding(16)
                    .style(appearance::popup)
            )),
        ]
        .width(Fill)
        .height(Fill)
        .into()
    })
    .into()
}

fn group_members(panel: &app::PeerPanel) -> Element<'_, app::Message> {
    let mut list = column![].spacing(5);
    match panel.members.as_ref() {
        None => list = list.push(text("Loading members…")),
        Some(Err(error)) => {
            list = list.push(text(*error).style(appearance::error_text)).push(
                button("Retry")
                    .style(appearance::toolbar_action)
                    .on_press(app::Message::LoadGroupPage(panel.member_offset)),
            );
        }
        Some(Ok(page)) => {
            if page.names.is_empty() {
                list = list.push(text("No visible members").style(appearance::muted_text));
            }
            for name in &page.names {
                list = list.push(text(name));
            }
            let previous = (page.offset > 0).then_some(app::Message::LoadGroupPage(
                (page.offset - crate::domain::GROUP_PAGE_SIZE).max(0),
            ));
            let next = page.next.map(app::Message::LoadGroupPage);
            if previous.is_some() || next.is_some() {
                list = list.push(
                    row![
                        button("Previous")
                            .style(appearance::toolbar_action)
                            .on_press_maybe(previous),
                        button("Next")
                            .style(appearance::toolbar_action)
                            .on_press_maybe(next),
                    ]
                    .spacing(6),
                );
            }
        }
    }
    list.into()
}

pub(in crate::ui) fn attachment_review<'a>(
    state: &'a app::State,
    review: &'a app::AttachmentReview,
) -> Element<'a, app::Message> {
    let attachments = state.attachments();
    let single = attachments.len() == 1;
    let can_send = state.composer_can_submit();
    let can_paste = state.can_paste_attachments();
    let ime_preedit = state.ime_preedit();
    let files = column(attachments.iter().enumerate().map(|(index, file)| {
        let mut item = column![
            row![
                text(file.name())
                    .size(ty::CAPTION)
                    .wrapping(iced::widget::text::Wrapping::None)
                    .width(Fill),
                icon_button(
                    Icon::Close,
                    "Remove attachment",
                    30,
                    Some(app::Message::RemoveAttachment(index)),
                    appearance::toolbar_action,
                ),
            ]
            .align_y(iced::Alignment::Center)
        ];
        if let Some(picture) = state.attachment_picture(file) {
            let preview = image(picture.thumbnail.clone())
                .content_fit(ContentFit::Contain)
                .width(Fill)
                .height(if single { 186 } else { 134 });
            item = item.push(
                container(preview)
                    .width(Fill)
                    .style(appearance::conversation),
            );
        }
        item.into()
    }))
    .spacing(m::GAP);
    let caption = text_editor(&review.caption)
        .id(app::ATTACHMENT_CAPTION_ID)
        .placeholder("Add a caption")
        .min_height(46)
        .max_height(62)
        .padding(m::EDITOR_PADDING)
        .size(ty::MESSAGE_SIZE)
        .style(appearance::composer)
        .on_action(app::Message::AttachmentCaption)
        .key_binding(move |press| {
            if !matches!(press.status, text_editor::Status::Focused { .. }) {
                return None;
            }
            if press.modified_key == Key::Named(Named::Enter) && !ime_preedit {
                return if press.modifiers.shift() {
                    Some(text_editor::Binding::Enter)
                } else {
                    can_send.then_some(text_editor::Binding::Custom(app::Message::Submit))
                };
            }
            match text_editor::Binding::from_key_press(press) {
                Some(text_editor::Binding::Paste) if can_paste && !ime_preedit => Some(
                    text_editor::Binding::Custom(app::Message::PasteIntoComposer),
                ),
                binding => binding,
            }
        });
    let mut dialog = column![
        text(
            if single && state.attachment_picture(&attachments[0]).is_some() {
                "Send an image"
            } else {
                "Send attachments"
            }
        )
        .size(ty::DIALOG_TITLE),
        container(scrollable(files)).max_height(220),
        checkbox(review.as_document)
            .label(if single {
                "Send as a document"
            } else {
                "Send images as documents"
            })
            .on_toggle_maybe(
                state
                    .can_change_photo_mode()
                    .then_some(app::Message::SendImagesAsDocuments)
            ),
        caption,
    ]
    .spacing(m::GAP);
    if let Some(error) = state.send_error() {
        dialog = dialog.push(text(error).size(ty::CAPTION).style(appearance::error_text));
    } else if state.attachments_preparing() {
        dialog = dialog.push(text("Preparing image preview…").size(ty::CAPTION));
    } else if !state.can_send_selected_attachments() {
        dialog = dialog.push(
            text("This chat does not allow the selected attachment types.")
                .size(ty::CAPTION)
                .style(appearance::error_text),
        );
    }
    dialog = dialog.push(
        row![
            focus_button(
                button("Add files")
                    .style(appearance::toolbar_action)
                    .height(36),
                state
                    .can_choose_attachments()
                    .then_some(app::Message::ChooseAttachments),
                None
            ),
            space().width(Fill),
            focus_button(
                button("Cancel")
                    .style(appearance::toolbar_action)
                    .height(36),
                Some(app::Message::CancelAttachmentReview),
                None
            ),
            focus_button(
                button("Send").style(appearance::primary_action).height(36),
                can_send.then_some(app::Message::Submit),
                None
            ),
        ]
        .spacing(m::GAP),
    );
    stack![
        container(space())
            .width(Fill)
            .height(Fill)
            .style(|_| { container::Style::default().background(Color::BLACK.scale_alpha(0.55)) }),
        center(opaque(
            container(dialog)
                .width(440)
                .padding(20)
                .style(appearance::popup)
        )),
    ]
    .width(Fill)
    .height(Fill)
    .into()
}

pub(in crate::ui) fn message_menu(
    state: &app::State,
    menu: app::MessageMenu,
) -> Element<'_, app::Message> {
    let chat_id = state.open_chat_id();
    let reaction_menu = state.reaction_menu();
    let reaction_pending = state.reaction_pending();
    let pinned = state
        .referenceable_message(menu.message_id)
        .is_some_and(|message| message.is_pinned);
    let can_change_pin = state.can_change_message_pin();
    let can_reply = !state.is_editing();
    let can_forward = !state.forward_pending();
    let can_change = !state.is_editing() && !state.mutation_pending();
    responsive(move |available| {
        if let (Some(chat_id), Some(reaction_menu)) = (chat_id, reaction_menu) {
            let mut panel = column![].spacing(4);
            match reaction_menu.choices.as_ref() {
                Some(Ok(choices)) if choices.is_empty() => {
                    panel = panel.push(text("No available reactions").size(ty::CAPTION));
                }
                Some(Ok(choices)) => {
                    for choices in choices.chunks(5) {
                        let mut cells = row![].spacing(2);
                        for kind in choices {
                            cells = cells.push(
                                button(text(kind.glyph()).size(19))
                                    .padding(4)
                                    .style(appearance::toolbar_action)
                                    .on_press_maybe((!reaction_pending).then(|| {
                                        app::Message::ToggleReaction(
                                            crate::domain::MessageAddress {
                                                chat_id,
                                                message_id: menu.message_id,
                                            },
                                            kind.clone(),
                                        )
                                    })),
                            );
                        }
                        panel = panel.push(cells);
                    }
                }
                Some(Err(error)) => panel = panel.push(text(error).size(ty::CAPTION)),
                None => panel = panel.push(text("Loading reactions…").size(ty::CAPTION)),
            }
            let rows = reaction_menu
                .choices
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .map_or(1, |choices| choices.len().div_ceil(5).max(1));
            let height = (34.0 * rows as f32 + 2.0 * m::MENU_PADDING)
                .min((available.height - 16.0).max(1.0))
                .min(250.0);
            return pin(opaque(
                container(iced::widget::scrollable(panel))
                    .width(m::MENU_WIDTH)
                    .height(height)
                    .padding(m::MENU_PADDING)
                    .style(appearance::popup),
            ))
            .position(menu_position(menu.position, available, height))
            .into();
        }
        let mut actions = column![
            menu_button(
                "Reply",
                can_reply.then_some(app::Message::SelectReply(menu.message_id))
            ),
            menu_button(
                "React",
                (!reaction_pending).then_some(app::Message::OpenReactionMenu)
            ),
            menu_button(
                "Forward",
                can_forward.then_some(app::Message::StartForward(menu.message_id))
            ),
        ]
        .spacing(m::MENU_SPACING);
        let mut item_count = 3;
        let mut separator = 0.0;
        if menu.actions.can_pin {
            actions = actions.push(menu_button(
                if pinned {
                    "Unpin message"
                } else {
                    "Pin message"
                },
                can_change_pin.then_some(app::Message::ToggleMessagePin),
            ));
            item_count += 1;
        }
        if menu.actions.can_edit {
            actions = actions.push(menu_button(
                "Edit",
                can_change.then_some(app::Message::StartEdit(menu.message_id)),
            ));
            item_count += 1;
        }
        if menu.actions.can_delete_for_self || menu.actions.can_delete_for_everyone {
            actions = actions.push(iced::widget::rule::horizontal(1).style(appearance::divider));
            separator = 1.0 + m::MENU_SPACING;
            actions = actions.push(menu_button(
                "Delete",
                can_change.then_some(app::Message::ShowDeleteConfirmation(menu.message_id)),
            ));
            item_count += 1;
        }
        if menu.request_id.is_some() {
            actions = actions.push(
                container(text("Checking actions…").size(ty::CAPTION))
                    .height(m::MENU_ITEM_HEIGHT)
                    .center_y(m::MENU_ITEM_HEIGHT),
            );
            item_count += 1;
        }
        let height = m::MENU_PADDING * 2.0
            + m::MENU_ITEM_HEIGHT * item_count as f32
            + m::MENU_SPACING * (item_count - 1) as f32
            + separator;
        let panel = container(actions)
            .width(m::MENU_WIDTH)
            .height(height)
            .padding(m::MENU_PADDING)
            .style(appearance::popup);
        pin(opaque(panel))
            .position(menu_position(menu.position, available, height))
            .into()
    })
    .into()
}

pub(in crate::ui) fn pinned_banner(pin: &crate::domain::PinnedEntry) -> Element<'_, app::Message> {
    let summary = column![
        text("Pinned message")
            .size(ty::CAPTION)
            .font(ty::HEADING_FONT),
        super::labels::line(pin.text.as_ref(), ty::BODY_FONT, ty::PREVIEW, 18.0, true),
    ]
    .width(Fill);
    container(
        row![
            focus_button(
                button(summary)
                    .width(Fill)
                    .style(appearance::toolbar_action),
                Some(app::Message::JumpToPinned(pin.id)),
                None
            ),
            focus_button(
                button("All pins").style(appearance::toolbar_action),
                Some(app::Message::OpenPinnedPage(0)),
                None
            ),
        ]
        .align_y(iced::Alignment::Center)
        .spacing(8),
    )
    .padding([3, 12])
    .width(Fill)
    .style(appearance::surface)
    .into()
}

pub(in crate::ui) fn pinned_page(pinned: &app::PinnedMessages) -> Element<'_, app::Message> {
    responsive(move |bounds| {
        let mut content = column![
            row![
                text("Pinned messages").font(ty::HEADING_FONT).width(Fill),
                icon_button(
                    Icon::Close,
                    "Close pins (Esc)",
                    32,
                    Some(app::Message::ClosePinnedPage),
                    appearance::toolbar_action
                ),
            ]
            .align_y(iced::Alignment::Center)
        ]
        .spacing(6);
        match pinned.page.as_ref() {
            None => content = content.push(text("Loading pinned messages…")),
            Some(Err(error)) => {
                content = content
                    .push(text(*error).style(appearance::error_text))
                    .push(
                        button("Retry")
                            .style(appearance::toolbar_action)
                            .on_press(app::Message::OpenPinnedPage(pinned.from)),
                    );
            }
            Some(Ok(page)) => {
                if page.entries.is_empty() {
                    content = content.push(text("No pinned messages found."));
                }
                for pin in &page.entries {
                    content = content.push(focus_button(
                        button(text(pin.text.as_ref()))
                            .style(appearance::toolbar_action)
                            .width(Fill),
                        Some(app::Message::JumpToPinned(pin.id)),
                        None,
                    ));
                }
                if let Some(next) = page.next.filter(|&next| next != pinned.from) {
                    content = content.push(
                        button("More pins")
                            .style(appearance::toolbar_action)
                            .on_press(app::Message::OpenPinnedPage(next)),
                    );
                }
            }
        }
        stack![
            opaque(
                iced::widget::mouse_area(container(space()).width(Fill).height(Fill).style(|_| {
                    container::Style::default().background(Color::BLACK.scale_alpha(0.4))
                }))
                .on_press(app::Message::ClosePinnedPage)
            ),
            center(opaque(
                container(scrollable(content))
                    .width(420.0_f32.min(bounds.width - 24.0))
                    .max_height(520.0_f32.min(bounds.height - 24.0))
                    .padding(16)
                    .style(appearance::popup)
            )),
        ]
        .width(Fill)
        .height(Fill)
        .into()
    })
    .into()
}

pub(in crate::ui) fn chat_menu(
    menu: app::ChatMenu,
    chat: &crate::domain::ChatSummary,
    pending: bool,
    muted: bool,
) -> Element<'static, app::Message> {
    let pinned = chat.is_pinned;
    let archived = chat.is_archived;
    let can_move = !chat.is_saved_messages || archived;
    let can_mute = !chat.is_saved_messages;
    let inherited = chat.notifications.mute.is_none();
    responsive(move |available| {
        if menu.mute_menu {
            use crate::domain::MuteAction;
            let choices = [
                ("Mute for 1 hour", MuteAction::For(3600)),
                ("Mute for 8 hours", MuteAction::For(28_800)),
                ("Mute for 1 day", MuteAction::For(86_400)),
                ("Mute forever", MuteAction::Forever),
                ("Unmute", MuteAction::Unmute),
                ("Use default", MuteAction::Inherit),
            ];
            let height = m::MENU_PADDING * 2.0
                + choices.len() as f32 * m::MENU_ITEM_HEIGHT
                + (choices.len() - 1) as f32 * m::MENU_SPACING;
            let actions = column(choices.into_iter().map(|(label, action)| {
                menu_button(
                    label,
                    (!pending && (action != MuteAction::Inherit || !inherited))
                        .then_some(app::Message::SetChatMute(action)),
                )
            }))
            .spacing(m::MENU_SPACING);
            return pin(opaque(
                container(actions)
                    .width(m::MENU_WIDTH)
                    .height(height)
                    .padding(m::MENU_PADDING)
                    .style(appearance::popup),
            ))
            .position(menu_position(menu.position, available, height))
            .into();
        }
        let label = if pinned { "Unpin chat" } else { "Pin chat" };
        let mut actions = column![menu_button(
            label,
            (!pending).then_some(app::Message::ToggleChatPin)
        )]
        .spacing(m::MENU_SPACING);
        let mut height = m::MENU_ITEM_HEIGHT + m::MENU_PADDING * 2.0;
        if can_move {
            actions = actions.push(menu_button(
                if archived {
                    "Move out of archive"
                } else {
                    "Move to archive"
                },
                (!pending).then_some(app::Message::ToggleChatArchive),
            ));
            height += m::MENU_ITEM_HEIGHT + m::MENU_SPACING;
        }
        if can_mute {
            actions = actions.push(menu_button(
                if muted {
                    "Muted · Notification settings"
                } else {
                    "Mute notifications"
                },
                (!pending).then_some(app::Message::OpenMuteMenu),
            ));
            height += m::MENU_ITEM_HEIGHT + m::MENU_SPACING;
        }
        pin(opaque(
            container(actions)
                .width(m::MENU_WIDTH)
                .height(height)
                .padding(m::MENU_PADDING)
                .style(appearance::popup),
        ))
        .position(menu_position(menu.position, available, height))
        .into()
    })
    .into()
}

fn menu_button(
    label: &'static str,
    action: Option<app::Message>,
) -> Element<'static, app::Message> {
    let style = if label == "Delete" {
        appearance::destructive_action
    } else {
        appearance::toolbar_action
    };
    focus_button(
        button(label)
            .style(style)
            .width(Fill)
            .padding([0, 10])
            .height(m::MENU_ITEM_HEIGHT),
        action,
        None,
    )
}

fn menu_position(cursor: Point, available: Size, height: f32) -> Point {
    fn axis(anchor: f32, available: f32, span: f32) -> f32 {
        let max = available - span - 8.0;
        if max < 8.0 {
            return 0.0;
        }
        let origin = if anchor <= max { anchor } else { anchor - span };
        origin.clamp(8.0, max)
    }
    Point::new(
        axis(cursor.x, available.width, m::MENU_WIDTH),
        axis(cursor.y, available.height, height),
    )
}

pub(in crate::ui) fn media_viewer<'a>(
    viewer: &app::MediaViewer,
    preview: Option<&image::Handle>,
) -> Element<'a, app::Message> {
    use app::MediaViewerStatus;

    let header = row![
        text(viewer.source.label())
            .size(ty::DIALOG_TITLE)
            .color(Color::WHITE),
        space().width(Fill),
        icon_button(
            Icon::Close,
            "Close viewer (Esc)",
            40,
            Some(app::Message::CloseMedia),
            appearance::viewer_action
        ),
    ]
    .align_y(iced::alignment::Vertical::Center)
    .height(48);
    let body: Element<'a, app::Message> = match preview {
        Some(handle) => image(handle.clone())
            .width(Fill)
            .height(Fill)
            .content_fit(ContentFit::Contain)
            .into(),
        None => center(text(viewer.source.label()).color(Color::WHITE)).into(),
    };
    let mut content = column![header, body].spacing(m::GAP_SECTION);
    let status = match viewer.status {
        MediaViewerStatus::Waiting => Some("Opening…"),
        MediaViewerStatus::ShowingPhoto => None,
        MediaViewerStatus::Transferring(MediaViewProgress::Downloading { downloaded, total }) => {
            if let Some(total) = total {
                let fraction = (downloaded as f32 / total as f32).min(1.0);
                content = content.push(progress_bar(0.0..=1.0, fraction).girth(6));
            }
            Some("Downloading…")
        }
        MediaViewerStatus::Transferring(MediaViewProgress::Playing) => {
            let timeline = viewer.video;
            let action = if timeline.ended {
                "Replay"
            } else if timeline.paused {
                "Play"
            } else {
                "Pause"
            };
            let duration = |millis: u64| {
                super::message::media_duration(u32::try_from(millis / 1000).unwrap_or(u32::MAX))
            };
            let mut controls = row![focus_button(
                button(action)
                    .style(appearance::viewer_action)
                    .width(76)
                    .height(40),
                Some(app::Message::ToggleVideoPause),
                None
            )]
            .align_y(iced::Alignment::Center)
            .spacing(m::GAP_INLINE);
            if timeline.duration_ms > 0 {
                let end = timeline.duration_ms as f64;
                let position = timeline.position_ms.min(timeline.duration_ms) as f64;
                controls = controls
                    .push(
                        slider(0.0..=end, position, |position| {
                            app::Message::SeekVideo(position as u64)
                        })
                        .step(100.0),
                    )
                    .push(
                        text(format!(
                            "{} / {}",
                            duration(timeline.position_ms),
                            duration(timeline.duration_ms),
                        ))
                        .color(Color::WHITE),
                    );
            }
            content = content.push(controls);
            None
        }
        MediaViewerStatus::Failed(error) => Some(error),
    };
    if let Some(status) = status {
        content = content.push(text(status).color(Color::WHITE));
    }
    opaque(
        container(content)
            .width(Fill)
            .height(Fill)
            .padding(m::DIALOG_PADDING)
            .style(|_| container::Style::default().background(Color::BLACK.scale_alpha(0.92))),
    )
}

pub(in crate::ui) fn delete_confirmation<'a>(
    confirmation: &app::DeleteConfirmation,
    original: Option<&ChatMessage>,
    pending: bool,
    error: Option<&'a str>,
) -> Element<'a, app::Message> {
    let mut actions = row![focus_button(
        button(if pending { "Close" } else { "Cancel" })
            .style(appearance::toolbar_action)
            .height(36),
        Some(app::Message::CancelDelete),
        Some("delete-cancel".into())
    )]
    .spacing(m::GAP);
    if confirmation.actions.can_delete_for_self {
        actions = actions.push(focus_button(
            button("Delete for me")
                .height(36)
                .style(appearance::destructive_action),
            (!pending).then_some(app::Message::ConfirmDelete(DeleteScope::ForSelf)),
            None,
        ));
    }
    if confirmation.actions.can_delete_for_everyone {
        actions = actions.push(focus_button(
            button("Delete for everyone")
                .height(36)
                .style(appearance::destructive_action),
            (!pending).then_some(app::Message::ConfirmDelete(DeleteScope::ForEveryone)),
            None,
        ));
    }
    let mut dialog = column![
        text(if pending {
            "Deleting message…"
        } else {
            "Delete this message?"
        })
        .size(ty::DIALOG_TITLE),
    ]
    .spacing(m::GAP_SECTION);
    if let Some(original) = original {
        dialog = dialog.push(
            text(
                MessagePreview::message_snippet(&original.text, &original.text_runs).into_string(),
            )
            .size(ty::PREVIEW),
        );
    }
    dialog = dialog.push(actions.wrap());
    if let Some(error) = error {
        dialog = dialog.push(text(error).style(appearance::error_text));
    }
    center(opaque(
        container(dialog)
            .width(400)
            .padding(20)
            .style(appearance::popup),
    ))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_menu_stays_inside_the_window() {
        let window = Size::new(800.0, 600.0);
        assert_eq!(
            menu_position(Point::new(200.0, 300.0), window, 76.0),
            Point::new(200.0, 300.0)
        );
        assert_eq!(
            menu_position(Point::new(799.0, 599.0), window, 144.0),
            Point::new(584.0, 448.0)
        );
        assert_eq!(
            menu_position(Point::new(10.0, 10.0), Size::new(80.0, 50.0), 76.0),
            Point::ORIGIN
        );
    }
}
