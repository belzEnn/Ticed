//! Conversions from TDLib updates into shared application events.

use std::{borrow::Cow, cmp::Reverse, sync::Arc};

use tdlib_rs::{
    enums::{
        AuthorizationState as TdAuthorizationState, ChatList as TdChatList, ChatMemberStatus,
        ChatType, MessageContent, MessageOrigin, MessageReplyTo, NotificationSettingsScope,
        TextEntityType, ThumbnailFormat, Update,
    },
    types::{
        Chat, ChatPhotoInfo, File, FormattedText, Minithumbnail, Photo, TextEntity, Thumbnail,
    },
};

use crate::domain::{
    AuthorizationState, BackendEvent, ChatFolder, ChatKind, ChatLink, ChatList, ChatMessage,
    ChatSummary, ConnectionState, ConversationTarget, Document, DownloadProgress, LocalAttachment,
    MEDIA_MAX_EDGE, MEDIA_MAX_FILE_BYTES, MEDIA_MAX_INLINE_BYTES, MediaFormat, MediaKind,
    MediaPreview, MediaSource, MediaViewSource, MessageActions, MessageAddress, MessageBody,
    MessageLink, MessagePreview, MessageReply, SearchHit, SendPermissions, SenderId, TextRun,
    TextStyle, VIDEO_PREVIEW_PREFIX_BYTES, VIDEO_PREVIEW_THUMBNAIL_BYTES, VIEW_PHOTO_MAX_BYTES,
    VIEW_PHOTO_MAX_EDGE, VideoPreviewSource, conceal_spoilers,
};
use crate::domain::{MessageReaction, ReactionKind};

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(super) enum MessageSenderReference {
    Outgoing,
    User(i64),
    Chat(i64),
}

pub(super) fn td_chat_list(list: ChatList) -> TdChatList {
    match list {
        ChatList::Main => TdChatList::Main,
        ChatList::Archive => TdChatList::Archive,
        ChatList::Folder(chat_folder_id) => {
            TdChatList::Folder(tdlib_rs::types::ChatListFolder { chat_folder_id })
        }
    }
}

pub(super) fn chat_folders(update: tdlib_rs::types::UpdateChatFolders) -> Vec<ChatFolder> {
    const MAX_FOLDERS: usize = 32;
    let mut folders: Vec<_> = update
        .chat_folders
        .into_iter()
        .take(MAX_FOLDERS)
        .map(|folder| ChatFolder {
            list: ChatList::Folder(folder.id),
            title: MessagePreview::snippet(&folder.name.text.text),
        })
        .collect();
    let main_index = usize::try_from(update.main_chat_list_position)
        .unwrap_or_default()
        .min(folders.len());
    folders.insert(
        main_index,
        ChatFolder {
            list: ChatList::Main,
            title: "All chats".into(),
        },
    );
    folders
}

pub(super) fn chat(
    chat: &Chat,
    account_user_id: Option<i64>,
    list: &TdChatList,
) -> Option<ChatSummary> {
    let other = match list {
        TdChatList::Main => Some(TdChatList::Archive),
        TdChatList::Archive => Some(TdChatList::Main),
        TdChatList::Folder(_) => None,
    };
    if other.is_some_and(|other| chat.chat_lists.contains(&other)) {
        return None;
    }
    let position = chat
        .positions
        .iter()
        .find(|position| position.list == *list && position.order != 0)?;
    let mut summary = chat_summary(chat, account_user_id, position.order);
    summary.is_pinned = position.is_pinned;
    Some(summary)
}

pub(super) fn chat_summary(
    chat: &Chat,
    account_user_id: Option<i64>,
    position: i64,
) -> ChatSummary {
    let last_read_outbox_message_id = match &chat.r#type {
        tdlib_rs::enums::ChatType::Private(peer)
            if account_user_id.is_some_and(|account| account != peer.user_id) =>
        {
            Some(chat.last_read_outbox_message_id)
        }
        _ => None,
    };
    let last_message = chat.last_message.as_ref();
    ChatSummary {
        id: chat.id,
        is_saved_messages: matches!(&chat.r#type, ChatType::Private(peer) if Some(peer.user_id) == account_user_id),
        kind: match &chat.r#type {
            ChatType::Private(_) | ChatType::Secret(_) => ChatKind::Private,
            ChatType::Supergroup(group) if group.is_channel => ChatKind::Channel,
            ChatType::BasicGroup(_) | ChatType::Supergroup(_) => ChatKind::Group,
        },
        title: chat.title.clone(),
        avatar_file_id: avatar_file_id(chat.photo.as_ref()),
        last_message_id: last_message.map(|message| message.id),
        last_message_date: last_message
            .map(|message| message.date)
            .filter(|&date| date > 0),
        last_message_is_outgoing: last_message.is_some_and(|message| message.is_outgoing),
        last_message_preview: last_message.map_or_else(
            || "No messages yet".into(),
            |message| MessagePreview::snippet(&preview_text(&message.content)).into(),
        ),
        unread_count: chat.unread_count.max(0) as u32,
        last_read_inbox_message_id: chat.last_read_inbox_message_id,
        last_read_outbox_message_id,
        position,
        is_pinned: false,
        is_archived: chat.chat_lists.contains(&TdChatList::Archive),
        notifications: crate::domain::ChatNotifications {
            scope: domain_notification_scope(&notification_scope(chat)),
            mute: chat_mute(&chat.notification_settings),
        },
        can_receive_forwards: !matches!(chat.r#type, tdlib_rs::enums::ChatType::Secret(_)),
    }
}

pub(super) fn search_chat_hit(chat: &Chat) -> SearchHit {
    SearchHit {
        chat_id: chat.id,
        message_id: None,
        chat_title: search_chat_title(chat),
        snippet: None,
    }
}

pub(super) fn search_chat_title(chat: &Chat) -> Box<str> {
    MessagePreview::snippet(&chat.title)
}

pub(super) fn search_message_hit(
    chat_title: Box<str>,
    message: &tdlib_rs::types::Message,
) -> SearchHit {
    SearchHit {
        chat_id: message.chat_id,
        message_id: Some(message.id),
        chat_title,
        snippet: Some(MessagePreview::snippet(&preview_text(&message.content))),
    }
}

fn domain_notification_scope(
    scope: &NotificationSettingsScope,
) -> crate::domain::NotificationScope {
    use crate::domain::NotificationScope;
    match scope {
        NotificationSettingsScope::PrivateChats => NotificationScope::Private,
        NotificationSettingsScope::GroupChats => NotificationScope::Group,
        NotificationSettingsScope::ChannelChats => NotificationScope::Channel,
    }
}

pub(super) fn td_notification_scope(
    scope: crate::domain::NotificationScope,
) -> NotificationSettingsScope {
    use crate::domain::NotificationScope;
    match scope {
        NotificationScope::Private => NotificationSettingsScope::PrivateChats,
        NotificationScope::Group => NotificationSettingsScope::GroupChats,
        NotificationScope::Channel => NotificationSettingsScope::ChannelChats,
    }
}

pub(super) fn mute_until(seconds: i32) -> crate::domain::MuteUntil {
    use crate::domain::MuteUntil;
    if seconds <= 0 {
        MuteUntil::Unmuted
    } else if seconds > 366 * 24 * 60 * 60 {
        MuteUntil::Forever
    } else {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_secs() as i64);
        MuteUntil::Until(now + i64::from(seconds))
    }
}

fn chat_mute(
    settings: &tdlib_rs::types::ChatNotificationSettings,
) -> Option<crate::domain::MuteUntil> {
    (!settings.use_default_mute_for).then(|| mute_until(settings.mute_for))
}

pub(super) fn apply_mute(
    mut settings: tdlib_rs::types::ChatNotificationSettings,
    action: crate::domain::MuteAction,
) -> tdlib_rs::types::ChatNotificationSettings {
    use crate::domain::MuteAction;
    settings.use_default_mute_for = action == MuteAction::Inherit;
    settings.mute_for = match action {
        MuteAction::For(seconds) => seconds,
        MuteAction::Forever => i32::MAX,
        MuteAction::Unmute | MuteAction::Inherit => 0,
    };
    settings
}

pub(super) fn notification_scope(chat: &Chat) -> NotificationSettingsScope {
    match &chat.r#type {
        ChatType::Private(_) | ChatType::Secret(_) => NotificationSettingsScope::PrivateChats,
        ChatType::Supergroup(group) if group.is_channel => NotificationSettingsScope::ChannelChats,
        ChatType::BasicGroup(_) | ChatType::Supergroup(_) => NotificationSettingsScope::GroupChats,
    }
}

pub(super) fn notification_candidate(
    address: MessageAddress,
    chat: Chat,
    default_mute_for: i32,
) -> BackendEvent {
    let muted = if chat.notification_settings.use_default_mute_for {
        default_mute_for > 0
    } else {
        chat.notification_settings.mute_for > 0
    };
    BackendEvent::NotificationCandidate {
        address,
        title: chat.title,
        muted,
        last_read_message_id: chat.last_read_inbox_message_id,
    }
}

pub(super) fn send_permissions_changed(update: &Update, chat_id: i64, peer: &ChatType) -> bool {
    match (update, peer) {
        (Update::ChatPermissions(update), _) => update.chat_id == chat_id,
        (Update::ChatBlockList(update), _) => update.chat_id == chat_id,
        (Update::BasicGroup(update), ChatType::BasicGroup(peer)) => {
            update.basic_group.id == peer.basic_group_id
        }
        (Update::Supergroup(update), ChatType::Supergroup(peer)) => {
            update.supergroup.id == peer.supergroup_id
        }
        (Update::User(update), ChatType::Private(peer)) => update.user.id == peer.user_id,
        _ => false,
    }
}

pub(super) fn group_send_permissions(
    status: &ChatMemberStatus,
    is_channel: bool,
    permissions: &tdlib_rs::types::ChatPermissions,
) -> SendPermissions {
    let unrestricted = |allowed| SendPermissions {
        text: allowed,
        documents: allowed,
        photos: allowed,
        stickers: allowed,
        voice: allowed,
    };
    let member = |permissions: &tdlib_rs::types::ChatPermissions| SendPermissions {
        text: permissions.can_send_basic_messages,
        documents: permissions.can_send_documents,
        photos: permissions.can_send_photos,
        stickers: permissions.can_send_other_messages,
        voice: permissions.can_send_voice_notes,
    };
    match status {
        ChatMemberStatus::Creator(owner) => unrestricted(owner.is_member || is_channel),
        ChatMemberStatus::Administrator(admin) => {
            unrestricted(!is_channel || admin.rights.can_post_messages)
        }
        ChatMemberStatus::Member(_) if !is_channel => member(permissions),
        ChatMemberStatus::Restricted(restricted) if !is_channel && restricted.is_member => {
            member(&restricted.permissions)
        }
        _ => SendPermissions::default(),
    }
}

fn avatar_file_id(photo: Option<&ChatPhotoInfo>) -> Option<i32> {
    let file = &photo?.small;
    (downloadable_file(file) && (0..=MEDIA_MAX_FILE_BYTES as i64).contains(&file_size(file)))
        .then_some(file.id)
}

pub(super) fn message_sender(message: &tdlib_rs::types::Message) -> MessageSenderReference {
    if message.is_outgoing {
        return MessageSenderReference::Outgoing;
    }
    sender_reference(&message.sender_id)
}

pub(super) fn sender_reference(sender: &tdlib_rs::enums::MessageSender) -> MessageSenderReference {
    match sender {
        tdlib_rs::enums::MessageSender::User(sender) => {
            MessageSenderReference::User(sender.user_id)
        }
        tdlib_rs::enums::MessageSender::Chat(sender) => {
            MessageSenderReference::Chat(sender.chat_id)
        }
    }
}

pub(super) fn origin_sender(origin: &MessageOrigin) -> Option<MessageSenderReference> {
    match origin {
        MessageOrigin::User(origin) => Some(MessageSenderReference::User(origin.sender_user_id)),
        MessageOrigin::Chat(origin) => Some(MessageSenderReference::Chat(origin.sender_chat_id)),
        MessageOrigin::Channel(origin) => Some(MessageSenderReference::Chat(origin.chat_id)),
        MessageOrigin::HiddenUser(_) => None,
    }
}

pub(super) fn input_reply(message_id: i64) -> tdlib_rs::enums::InputMessageReplyTo {
    tdlib_rs::enums::InputMessageReplyTo::Message(tdlib_rs::types::InputMessageReplyToMessage {
        message_id,
        quote: None,
        checklist_task_id: 0,
    })
}

pub(super) fn remote_draft(
    draft: Option<tdlib_rs::types::DraftMessage>,
) -> Option<crate::domain::ChatDraft> {
    let draft = draft?;
    let tdlib_rs::enums::InputMessageContent::InputMessageText(content) = draft.input_message_text
    else {
        return None;
    };
    Some(crate::domain::ChatDraft {
        text: content.text.text,
        date: draft.date,
    })
}

pub(super) fn td_draft(text: String, date: i32) -> Option<tdlib_rs::types::DraftMessage> {
    (!text.is_empty()).then(|| tdlib_rs::types::DraftMessage {
        date,
        input_message_text: input_text_content(text, false),
        reply_to: None,
        effect_id: 0,
        suggested_post_info: None,
    })
}

pub(super) fn input_text_content(
    text: String,
    clear_draft: bool,
) -> tdlib_rs::enums::InputMessageContent {
    tdlib_rs::enums::InputMessageContent::InputMessageText(tdlib_rs::types::InputMessageText {
        text: tdlib_rs::types::FormattedText {
            text,
            entities: Vec::new(),
        },
        link_preview_options: None,
        clear_draft,
    })
}

pub(super) fn sticker_packs(
    sets: tdlib_rs::enums::StickerSets,
) -> Box<[crate::domain::StickerPack]> {
    let tdlib_rs::enums::StickerSets::StickerSets(sets) = sets;
    sets.sets
        .into_iter()
        .map(|set| crate::domain::StickerPack {
            id: set.id,
            title: set.title.into_boxed_str(),
        })
        .collect()
}

pub(super) fn stickers(set: tdlib_rs::enums::StickerSet) -> Box<[crate::domain::StickerChoice]> {
    let tdlib_rs::enums::StickerSet::StickerSet(set) = set;
    set.stickers
        .into_iter()
        .filter(|sticker| sticker.sticker.id > 0)
        .map(|sticker| {
            let preview = sticker_preview(&sticker);
            crate::domain::StickerChoice {
                file_id: sticker.sticker.id,
                width: sticker.width,
                height: sticker.height,
                emoji: sticker.emoji.into_boxed_str(),
                preview,
            }
        })
        .collect()
}

fn sticker_preview(sticker: &tdlib_rs::types::Sticker) -> Option<MediaSource> {
    static_thumbnail(sticker.thumbnail.as_ref()).or_else(|| {
        matches!(sticker.format, tdlib_rs::enums::StickerFormat::Webp)
            .then(|| thumbnail_file(&sticker.sticker, MediaFormat::Webp))
            .flatten()
    })
}

pub(super) fn input_sticker(
    sticker: crate::domain::StickerChoice,
) -> tdlib_rs::enums::InputMessageContent {
    use tdlib_rs::{enums, types};
    enums::InputMessageContent::InputMessageSticker(types::InputMessageSticker {
        sticker: enums::InputFile::Id(types::InputFileId {
            id: sticker.file_id,
        }),
        thumbnail: None,
        width: sticker.width,
        height: sticker.height,
        emoji: sticker.emoji.into(),
    })
}

pub(super) fn input_voice(clip: &crate::domain::VoiceClip) -> tdlib_rs::enums::InputMessageContent {
    use tdlib_rs::{enums, types};
    enums::InputMessageContent::InputMessageVoiceNote(types::InputMessageVoiceNote {
        voice_note: enums::InputFile::Local(types::InputFileLocal {
            path: clip.file.path().into(),
        }),
        duration: clip.seconds as i32,
        waveform: String::new(),
        caption: None,
        self_destruct_type: None,
    })
}

pub(super) fn outgoing_content(
    text: String,
    document: Option<&LocalAttachment>,
    photo_dimensions: Option<(u32, u32)>,
) -> tdlib_rs::enums::InputMessageContent {
    use tdlib_rs::{enums, types};

    let Some(document) = document else {
        return input_text_content(text, false);
    };
    let file = enums::InputFile::Local(types::InputFileLocal {
        path: document.path().into(),
    });
    let caption = (!text.is_empty()).then_some(FormattedText {
        text,
        entities: Vec::new(),
    });
    match photo_dimensions {
        Some((width, height)) => {
            enums::InputMessageContent::InputMessagePhoto(types::InputMessagePhoto {
                photo: file,
                width: width as i32,
                height: height as i32,
                caption,
                thumbnail: None,
                added_sticker_file_ids: Vec::new(),
                show_caption_above_media: false,
                self_destruct_type: None,
                has_spoiler: false,
            })
        }
        None => enums::InputMessageContent::InputMessageDocument(types::InputMessageDocument {
            document: file,
            thumbnail: None,
            disable_content_type_detection: true,
            caption,
        }),
    }
}

fn formatted_preview(formatted: &FormattedText) -> Cow<'_, str> {
    if !formatted
        .entities
        .iter()
        .any(|entity| entity.r#type == TextEntityType::Spoiler)
    {
        return Cow::Borrowed(&formatted.text);
    }
    let runs = text_runs(&formatted.text, &formatted.entities);
    conceal_spoilers(&formatted.text, &runs)
}

fn preview_text(content: &MessageContent) -> Cow<'_, str> {
    match content {
        MessageContent::MessageText(message) => formatted_preview(&message.text),
        MessageContent::MessagePhoto(message) => {
            caption_preview(&message.caption, MediaKind::Photo.label())
        }
        MessageContent::MessageAnimation(message) => {
            caption_preview(&message.caption, MediaKind::Gif.label())
        }
        MessageContent::MessageVideo(message) => caption_preview(&message.caption, "Video"),
        MessageContent::MessageVoiceNote(message) => {
            caption_preview(&message.caption, "Voice message")
        }
        MessageContent::MessageSticker(_) => Cow::Borrowed(MediaKind::Sticker.label()),
        MessageContent::MessageDocument(message) => {
            caption_preview(&message.caption, MediaKind::Document.label())
        }
        _ => Cow::Borrowed("Unsupported message"),
    }
}

fn caption_preview<'a>(caption: &'a FormattedText, label: &'static str) -> Cow<'a, str> {
    if caption.text.trim().is_empty() {
        Cow::Borrowed(label)
    } else {
        formatted_preview(caption)
    }
}

pub(super) fn original_preview(
    message: &tdlib_rs::types::Message,
    sender_name: &str,
) -> MessagePreview {
    MessagePreview::from_text(sender_name, &preview_text(&message.content), &[])
}

fn message_reply(message: &mut tdlib_rs::types::Message) -> Option<Box<MessageReply>> {
    let MessageReplyTo::Message(reply) = message.reply_to.take()? else {
        return None;
    };
    let quote = reply
        .quote
        .map(|quote| MessagePreview::snippet(&formatted_preview(&quote.text)))
        .filter(|quote| !quote.is_empty());
    Some(Box::new(MessageReply {
        chat_id: reply.chat_id,
        message_id: reply.message_id,
        quote,
        preview: None,
    }))
}

pub(super) fn chat_message(
    mut message: tdlib_rs::types::Message,
    sender_name: String,
    origin_name: Option<String>,
) -> ChatMessage {
    let sender_id = match message_sender(&message) {
        MessageSenderReference::User(id) if id > 0 => Some(SenderId::User(id)),
        MessageSenderReference::Chat(id) if id != 0 => Some(SenderId::Chat(id)),
        _ => None,
    };
    let reply = message_reply(&mut message);
    let forwarded_from = message.forward_info.map(|forward| {
        let name = match &forward.origin {
            MessageOrigin::HiddenUser(origin) => &origin.sender_name,
            _ => origin_name.as_deref().unwrap_or("Unknown sender"),
        };
        MessagePreview::snippet(name)
    });
    let media_protected = message.self_destruct_type.is_some();
    let MessageBody {
        text,
        text_runs,
        links,
        is_text,
        media,
    } = display_content(message.content, media_protected);
    ChatMessage {
        id: message.id,
        date: message.date,
        sender_name,
        sender_id,
        text,
        text_runs,
        links,
        is_outgoing: message.is_outgoing,
        send_status: match &message.sending_state {
            Some(tdlib_rs::enums::MessageSendingState::Pending(_)) => {
                crate::domain::SendStatus::Sending
            }
            Some(tdlib_rs::enums::MessageSendingState::Failed(failure)) => {
                crate::domain::SendStatus::Failed(send_failure_reason(&failure.error))
            }
            None => crate::domain::SendStatus::Sent,
        },
        can_reference: message.sending_state.is_none(),
        is_text,
        media,
        media_protected,
        can_save: message.can_be_saved,
        is_edited: message.edit_date > 0,
        spoilers_revealed: false,
        reply,
        forwarded_from,
        reactions: message_reactions(message.interaction_info),
        is_pinned: message.is_pinned,
    }
}

fn reaction_kind(kind: tdlib_rs::enums::ReactionType) -> ReactionKind {
    use tdlib_rs::enums::ReactionType;
    match kind {
        ReactionType::Emoji(value) => ReactionKind::Emoji(value.emoji.into_boxed_str()),
        ReactionType::CustomEmoji(value) => ReactionKind::CustomEmoji(value.custom_emoji_id),
        ReactionType::Paid => ReactionKind::Paid,
    }
}

pub(super) fn td_reaction(kind: ReactionKind) -> tdlib_rs::enums::ReactionType {
    use tdlib_rs::{enums::ReactionType, types};
    match kind {
        ReactionKind::Emoji(emoji) => ReactionType::Emoji(types::ReactionTypeEmoji {
            emoji: emoji.into(),
        }),
        ReactionKind::CustomEmoji(custom_emoji_id) => {
            ReactionType::CustomEmoji(types::ReactionTypeCustomEmoji { custom_emoji_id })
        }
        ReactionKind::Paid => ReactionType::Paid,
    }
}

pub(super) fn reaction_choices(
    value: tdlib_rs::enums::AvailableReactions,
    is_premium: bool,
) -> Box<[ReactionKind]> {
    let tdlib_rs::enums::AvailableReactions::AvailableReactions(value) = value;
    let mut seen = std::collections::HashSet::new();
    value
        .top_reactions
        .into_iter()
        .chain(value.recent_reactions)
        .chain(value.popular_reactions)
        .filter(|reaction| is_premium || !reaction.needs_premium)
        .map(|reaction| reaction_kind(reaction.r#type))
        .filter(|kind| *kind != ReactionKind::Paid && seen.insert(kind.clone()))
        .collect()
}

fn message_reactions(
    info: Option<tdlib_rs::types::MessageInteractionInfo>,
) -> Box<[MessageReaction]> {
    let Some(reactions) = info.and_then(|info| info.reactions) else {
        return Box::default();
    };
    reactions
        .reactions
        .into_iter()
        .map(|reaction| MessageReaction {
            kind: reaction_kind(reaction.r#type),
            count: reaction.total_count.max(0) as u32,
            chosen: reaction.is_chosen,
        })
        .collect()
}

pub(super) fn send_failure_reason(error: &tdlib_rs::types::Error) -> crate::domain::SendFailure {
    use crate::domain::SendFailure;

    match error.code {
        401 => SendFailure::SignInRequired,
        403 => SendFailure::PostingForbidden,
        420 | 429 => SendFailure::RateLimited,
        500..=599 => SendFailure::ServiceUnavailable,
        _ => SendFailure::Rejected,
    }
}

fn display_content(content: MessageContent, media_protected: bool) -> MessageBody {
    let (caption, media) = match content {
        MessageContent::MessageText(message) => (message.text, None),
        MessageContent::MessagePhoto(message) => {
            let photo = message.photo;
            let dimensions = photo_dimensions(&photo);
            let hidden = media_protected || message.has_spoiler || message.is_secret;
            let file_id = (!hidden).then(|| viewer_photo_file(&photo)).flatten();
            let source = if hidden {
                None
            } else {
                photo_thumbnail(&photo).or_else(|| inline_jpeg(photo.minithumbnail))
            };
            let mut preview = media_preview(
                MediaKind::Photo,
                dimensions,
                hidden,
                message.show_caption_above_media,
                source,
            );
            if !hidden && (file_id.is_some() || preview.source.is_some()) {
                preview.viewer = Some(MediaViewSource::Photo { file_id });
            }
            (message.caption, Some(preview))
        }
        MessageContent::MessageAnimation(message) => {
            let animation = message.animation;
            let dimensions = dimensions(animation.width, animation.height).or_else(|| {
                let thumbnail = animation.thumbnail.as_ref()?;
                dimensions(thumbnail.width, thumbnail.height)
            });
            let hidden = media_protected || message.has_spoiler || message.is_secret;
            let source = if hidden {
                None
            } else {
                static_thumbnail(animation.thumbnail.as_ref())
                    .or_else(|| inline_jpeg(animation.minithumbnail))
            };
            (
                message.caption,
                Some(media_preview(
                    MediaKind::Gif,
                    dimensions,
                    hidden,
                    message.show_caption_above_media,
                    source,
                )),
            )
        }
        MessageContent::MessageVideo(message) => {
            let video = message.video;
            let dimensions = message
                .cover
                .as_ref()
                .and_then(photo_dimensions)
                .or_else(|| dimensions(video.width, video.height))
                .or_else(|| {
                    let thumbnail = video.thumbnail.as_ref()?;
                    dimensions(thumbnail.width, thumbnail.height)
                });
            let hidden = media_protected || message.has_spoiler || message.is_secret;
            let playback = (!hidden).then(|| video_playback_source(&video)).flatten();
            let source = if hidden {
                None
            } else {
                message
                    .cover
                    .as_ref()
                    .and_then(photo_thumbnail)
                    .or_else(|| static_thumbnail(video.thumbnail.as_ref()))
                    .or_else(|| inline_jpeg(message.cover.and_then(|cover| cover.minithumbnail)))
                    .or_else(|| inline_jpeg(video.minithumbnail))
            };
            let kind = MediaKind::Video {
                duration_seconds: u32::try_from(video.duration).unwrap_or_default(),
            };
            let mut preview = media_preview(
                kind,
                dimensions,
                hidden,
                message.show_caption_above_media,
                source,
            );
            preview.video = playback;
            if !hidden && downloadable_file(&video.video) {
                preview.viewer = Some(MediaViewSource::Video {
                    file_id: video.video.id,
                });
            }
            (message.caption, Some(preview))
        }
        MessageContent::MessageVoiceNote(message) => {
            let voice = message.voice_note;
            let hidden = media_protected;
            let kind = MediaKind::Voice {
                duration_seconds: u32::try_from(voice.duration).unwrap_or_default(),
            };
            let mut preview = media_preview(kind, None, hidden, false, None);
            if !hidden && downloadable_file(&voice.voice) {
                preview.viewer = Some(MediaViewSource::Voice {
                    file_id: voice.voice.id,
                });
            }
            (message.caption, Some(preview))
        }
        MessageContent::MessageDocument(message) => {
            let mut preview =
                MediaPreview::document(document_info(message.document, !media_protected));
            preview.hidden = media_protected;
            (message.caption, Some(preview))
        }
        MessageContent::MessageSticker(message) => {
            let sticker = message.sticker;
            let source = (!media_protected)
                .then(|| sticker_preview(&sticker))
                .flatten();
            (
                FormattedText::default(),
                Some(media_preview(
                    MediaKind::Sticker,
                    dimensions(sticker.width, sticker.height),
                    media_protected,
                    false,
                    source,
                )),
            )
        }
        _ => {
            return MessageBody {
                text: "Unsupported message".into(),
                text_runs: Box::default(),
                links: Box::default(),
                is_text: false,
                media: None,
            };
        }
    };
    let (text_runs, links) = formatted_content(&caption.text, &caption.entities, true);
    MessageBody {
        text: caption.text,
        text_runs,
        links,
        is_text: media.is_none(),
        media,
    }
}

fn document_info(document: tdlib_rs::types::Document, allowed: bool) -> Document {
    let file = document.document;
    Document {
        file_id: (allowed && downloadable_file(&file)).then_some(file.id),
        name: if document.file_name.trim().is_empty() {
            "Document".into()
        } else {
            document.file_name.into_boxed_str()
        },
        size: known_file_size(&file),
    }
}

pub(super) fn document_for_save(
    message: tdlib_rs::enums::Message,
    expected_file_id: i32,
) -> Option<Document> {
    let tdlib_rs::enums::Message::Message(message) = message;
    if !message.can_be_saved || message.self_destruct_type.is_some() {
        return None;
    }
    let MessageContent::MessageDocument(message) = message.content else {
        return None;
    };
    let document = document_info(message.document, true);
    (document.file_id == Some(expected_file_id)).then_some(document)
}

fn media_preview(
    kind: MediaKind,
    dimensions: Option<(u32, u32)>,
    hidden: bool,
    caption_above: bool,
    source: Option<MediaSource>,
) -> MediaPreview {
    let (width, height) = dimensions.unwrap_or((4, 3));
    MediaPreview {
        kind,
        width,
        height,
        hidden,
        caption_above,
        source,
        video: None,
        viewer: None,
        document: None,
    }
}

fn video_playback_source(video: &tdlib_rs::types::Video) -> Option<VideoPreviewSource> {
    let animated_thumbnail = video
        .thumbnail
        .as_ref()
        .filter(|thumbnail| {
            thumbnail.format == ThumbnailFormat::Mpeg4
                && downloadable_file(&thumbnail.file)
                && (0..=VIDEO_PREVIEW_THUMBNAIL_BYTES as i64).contains(&file_size(&thumbnail.file))
        })
        .map(|thumbnail| thumbnail.file.id);
    let video_file = (downloadable_file(&video.video)
        && (video.supports_streaming
            || (1..=VIDEO_PREVIEW_PREFIX_BYTES as i64).contains(&file_size(&video.video))))
    .then_some(video.video.id);
    if animated_thumbnail.is_none() && video_file.is_none() {
        return None;
    }
    let (width, height) = dimensions(video.width, video.height)
        .or_else(|| {
            let thumbnail = video.thumbnail.as_ref()?;
            dimensions(thumbnail.width, thumbnail.height)
        })
        .unwrap_or((16, 9));
    Some(VideoPreviewSource {
        animated_thumbnail,
        video_file,
        width,
        height,
    })
}

pub(super) fn video_prefix(file: tdlib_rs::enums::File, limit: u64) -> Option<(String, u64, bool)> {
    let tdlib_rs::enums::File::File(file) = file;
    if file.local.is_downloading_completed && (1..=limit as i64).contains(&file.size) {
        return Some((file.local.path, file.size as u64, true));
    }
    if file.local.download_offset != 0 || file.local.downloaded_prefix_size <= 0 {
        return None;
    }
    Some((
        file.local.path,
        (file.local.downloaded_prefix_size as u64).min(limit),
        false,
    ))
}

fn downloadable_file(file: &File) -> bool {
    file.id > 0 && (file.local.can_be_downloaded || file.local.is_downloading_completed)
}

fn file_size(file: &File) -> i64 {
    if file.size > 0 {
        file.size
    } else {
        file.expected_size
    }
}

fn viewer_photo_file(photo: &Photo) -> Option<i32> {
    photo
        .sizes
        .iter()
        .filter_map(|size| {
            let (width, height) = dimensions(size.width, size.height)?;
            (width.max(height) <= VIEW_PHOTO_MAX_EDGE
                && (0..=VIEW_PHOTO_MAX_BYTES as i64).contains(&file_size(&size.photo))
                && downloadable_file(&size.photo))
            .then_some((width * height, size.photo.id))
        })
        .max_by_key(|(area, _)| *area)
        .map(|(_, id)| id)
}

fn known_file_size(file: &File) -> Option<u64> {
    u64::try_from(file_size(file)).ok().filter(|&size| size > 0)
}

pub(super) fn download_file_status(
    file: tdlib_rs::enums::File,
    limit: u64,
) -> Result<(DownloadProgress, Option<String>), &'static str> {
    let tdlib_rs::enums::File::File(file) = file;
    let total = known_file_size(&file);
    if limit > 0 && total.is_some_and(|size| size > limit) {
        return Err("This photo exceeds the viewer size limit.");
    }
    let downloaded = u64::try_from(file.local.downloaded_size).unwrap_or_default();
    let progress = DownloadProgress { downloaded, total };
    let complete = file.local.is_downloading_completed && !file.local.path.is_empty();
    Ok((progress, complete.then_some(file.local.path)))
}

fn photo_dimensions(photo: &Photo) -> Option<(u32, u32)> {
    photo
        .sizes
        .iter()
        .filter_map(|size| dimensions(size.width, size.height))
        .max_by_key(|&(width, height)| u64::from(width) * u64::from(height))
        .or_else(|| {
            let thumbnail = photo.minithumbnail.as_ref()?;
            dimensions(thumbnail.width, thumbnail.height)
        })
}

fn photo_thumbnail(photo: &Photo) -> Option<MediaSource> {
    photo
        .sizes
        .iter()
        .filter_map(|size| {
            let (width, height) = dimensions_of_thumbnail(size.width, size.height)?;
            let source = thumbnail_file(&size.photo, MediaFormat::Jpeg)?;
            Some((width * height, source))
        })
        .max_by_key(|(area, _)| *area)
        .map(|(_, source)| source)
}

fn dimensions(width: i32, height: i32) -> Option<(u32, u32)> {
    (width > 0 && height > 0).then_some((width as u32, height as u32))
}

fn dimensions_of_thumbnail(width: i32, height: i32) -> Option<(u32, u32)> {
    dimensions(width, height).filter(|&(width, height)| width.max(height) <= MEDIA_MAX_EDGE)
}

fn thumbnail_file(file: &File, format: MediaFormat) -> Option<MediaSource> {
    let bytes = if file.size > 0 {
        file.size
    } else {
        file.expected_size
    };
    (file.id > 0
        && (file.local.can_be_downloaded || file.local.is_downloading_completed)
        && (0..=MEDIA_MAX_FILE_BYTES as i64).contains(&bytes))
    .then_some(MediaSource::Thumbnail {
        id: file.id,
        format,
    })
}

fn static_thumbnail(thumbnail: Option<&Thumbnail>) -> Option<MediaSource> {
    let thumbnail = thumbnail?;
    let format = match thumbnail.format {
        ThumbnailFormat::Jpeg => MediaFormat::Jpeg,
        ThumbnailFormat::Webp => MediaFormat::Webp,
        _ => return None,
    };
    dimensions_of_thumbnail(thumbnail.width, thumbnail.height)?;
    thumbnail_file(&thumbnail.file, format)
}

fn inline_jpeg(thumbnail: Option<Minithumbnail>) -> Option<MediaSource> {
    let thumbnail = thumbnail?;
    (!thumbnail.data.is_empty() && thumbnail.data.len() <= MEDIA_MAX_INLINE_BYTES)
        .then(|| MediaSource::InlineJpeg(Arc::from(thumbnail.data)))
}

pub(super) fn completed_thumbnail_path(file: tdlib_rs::enums::File) -> Option<String> {
    let tdlib_rs::enums::File::File(file) = file;
    (file.local.is_downloading_completed && file.size <= MEDIA_MAX_FILE_BYTES as i64)
        .then_some(file.local.path)
}

fn entity_style(kind: &TextEntityType) -> Option<TextStyle> {
    Some(match kind {
        TextEntityType::Spoiler => TextStyle::SPOILER,
        TextEntityType::Bold => TextStyle::BOLD,
        TextEntityType::Italic => TextStyle::ITALIC,
        TextEntityType::Underline => TextStyle::UNDERLINE,
        TextEntityType::Strikethrough => TextStyle::STRIKETHROUGH,
        TextEntityType::Code => TextStyle::CODE,
        TextEntityType::Pre | TextEntityType::PreCode(_) => TextStyle::PRE,
        TextEntityType::Url | TextEntityType::TextUrl(_) => TextStyle::LINK,
        _ => return None,
    })
}

fn text_runs(text: &str, entities: &[TextEntity]) -> Box<[TextRun]> {
    formatted_content(text, entities, false).0
}

fn formatted_content(
    text: &str,
    entities: &[TextEntity],
    capture_links: bool,
) -> (Box<[TextRun]>, Box<[MessageLink]>) {
    if entities.is_empty() {
        return (Box::default(), Box::default());
    }
    let ascii = text.is_ascii();
    let mut boundaries = None;
    let mut spans: Vec<_> = entities
        .iter()
        .filter_map(|entity| {
            let style = entity_style(&entity.r#type)?;
            let start = usize::try_from(entity.offset).ok()?;
            let length = usize::try_from(entity.length).ok()?;
            let end = start.checked_add(length)?;
            if start == end || end > text.len() {
                return None;
            }
            if ascii {
                return Some((start, end, style, &entity.r#type));
            }
            let boundaries = boundaries.get_or_insert_with(|| utf16_boundaries(text));
            let start = *boundaries.get(start)?;
            let end = *boundaries.get(end)?;
            (start != usize::MAX && end != usize::MAX).then_some((
                start,
                end,
                style,
                &entity.r#type,
            ))
        })
        .collect();
    if spans.is_empty() {
        return (Box::default(), Box::default());
    }

    // Visit enclosing spans first. A span that crosses an enclosing span's end
    // cannot be nested and is discarded.
    spans.sort_unstable_by_key(|&(start, end, _, _)| (start, Reverse(end)));
    let mut active: Vec<TextRun> = Vec::new();
    let mut runs = Vec::new();
    let mut links: Vec<MessageLink> = Vec::new();
    for (start, end, style, kind) in spans {
        while let Some(finished) = active.last().filter(|run| run.end <= start) {
            append_run(&mut runs, finished.end, finished.style);
            active.pop();
        }
        if active.last().is_some_and(|parent| end > parent.end) {
            if style == TextStyle::SPOILER {
                // A broken style range must not expose known hidden text.
                return (
                    Box::new([TextRun {
                        end: text.len(),
                        style: TextStyle::SPOILER,
                    }]),
                    Box::default(),
                );
            }
            continue;
        }
        if capture_links
            && style == TextStyle::LINK
            && links.last().is_none_or(|link| start >= link.end)
        {
            let target = match kind {
                TextEntityType::Url => &text[start..end],
                TextEntityType::TextUrl(link) => &link.url,
                _ => "",
            };
            if let Some(target) = ChatLink::parse(target) {
                links.push(MessageLink { start, end, target });
            }
        }
        let outer = active
            .last()
            .map_or_else(TextStyle::default, |run| run.style);
        append_run(&mut runs, start, outer);
        active.push(TextRun {
            end,
            style: outer.union(style),
        });
    }
    for run in active.into_iter().rev() {
        append_run(&mut runs, run.end, run.style);
    }
    append_run(&mut runs, text.len(), TextStyle::default());
    (runs.into_boxed_slice(), links.into_boxed_slice())
}

fn utf16_boundaries(text: &str) -> Vec<usize> {
    let mut boundaries = Vec::new();
    for (index, ch) in text.char_indices() {
        boundaries.push(index);
        if ch.len_utf16() == 2 {
            // This UTF-16 offset splits a surrogate pair.
            boundaries.push(usize::MAX);
        }
    }
    boundaries.push(text.len());
    boundaries
}

fn append_run(runs: &mut Vec<TextRun>, end: usize, style: TextStyle) {
    if end <= runs.last().map_or(0, |run| run.end) {
        return;
    }
    if let Some(last) = runs
        .last_mut()
        .filter(|run| run.style == style && !style.contains(TextStyle::LINK))
    {
        last.end = end;
    } else {
        runs.push(TextRun { end, style });
    }
}

pub(super) fn pinned_entry(message: tdlib_rs::types::Message) -> crate::domain::PinnedEntry {
    crate::domain::PinnedEntry {
        id: message.id,
        text: MessagePreview::snippet(&preview_text(&message.content)),
    }
}

pub(super) fn pinned_page(page: tdlib_rs::enums::FoundChatMessages) -> crate::domain::PinnedPage {
    let tdlib_rs::enums::FoundChatMessages::FoundChatMessages(page) = page;
    crate::domain::PinnedPage {
        entries: page
            .messages
            .into_iter()
            .filter(|entry| entry.is_pinned)
            .map(pinned_entry)
            .collect(),
        next: (page.next_from_message_id > 0).then_some(page.next_from_message_id),
    }
}

pub(super) fn message_actions(properties: tdlib_rs::enums::MessageProperties) -> MessageActions {
    let tdlib_rs::enums::MessageProperties::MessageProperties(properties) = properties;
    MessageActions {
        can_edit: properties.can_be_edited,
        can_pin: properties.can_be_pinned,
        can_delete_for_self: properties.can_be_deleted_only_for_self,
        can_delete_for_everyone: properties.can_be_deleted_for_all_users,
    }
}

pub(super) fn message_change(update: Update) -> Option<BackendEvent> {
    match update {
        Update::ChatPhoto(update) => Some(BackendEvent::ChatAvatarChanged {
            chat_id: update.chat_id,
            file_id: avatar_file_id(update.photo.as_ref()),
        }),
        Update::ChatReadInbox(update) => Some(BackendEvent::ChatInboxRead {
            chat_id: update.chat_id,
            last_read_message_id: update.last_read_inbox_message_id,
            unread_count: update.unread_count.max(0) as u32,
        }),
        Update::ChatReadOutbox(update) => Some(BackendEvent::ChatOutboxRead {
            chat_id: update.chat_id,
            last_read_message_id: update.last_read_outbox_message_id,
        }),
        Update::ChatAvailableReactions(update) => {
            Some(BackendEvent::ChatReactionChoicesChanged(update.chat_id))
        }
        Update::InstalledStickerSets(update)
            if update.sticker_type == tdlib_rs::enums::StickerType::Regular =>
        {
            Some(BackendEvent::InstalledStickersChanged)
        }
        Update::ChatNotificationSettings(update) => Some(BackendEvent::ChatMuteChanged {
            chat_id: update.chat_id,
            mute: chat_mute(&update.notification_settings),
        }),
        Update::ScopeNotificationSettings(update) => Some(BackendEvent::ScopeMuteChanged(
            domain_notification_scope(&update.scope),
            mute_until(update.notification_settings.mute_for),
        )),
        Update::MessageIsPinned(update) => Some(BackendEvent::MessagePinChanged {
            address: MessageAddress {
                chat_id: update.chat_id,
                message_id: update.message_id,
            },
            pinned: update.is_pinned,
        }),
        Update::MessageInteractionInfo(update) => Some(BackendEvent::MessageReactionsChanged {
            address: MessageAddress {
                chat_id: update.chat_id,
                message_id: update.message_id,
            },
            reactions: message_reactions(update.interaction_info),
        }),
        Update::MessageContent(update) => Some(BackendEvent::MessageContentChanged {
            address: MessageAddress {
                chat_id: update.chat_id,
                message_id: update.message_id,
            },
            body: display_content(update.new_content, false),
        }),
        Update::MessageEdited(update) if update.edit_date > 0 => {
            Some(BackendEvent::MessageEdited(MessageAddress {
                chat_id: update.chat_id,
                message_id: update.message_id,
            }))
        }
        Update::DeleteMessages(update) if !update.from_cache => {
            Some(BackendEvent::MessagesDeleted {
                chat_id: update.chat_id,
                message_ids: update.message_ids,
            })
        }
        _ => None,
    }
}

pub(super) fn connection_state(update: &Update) -> Option<ConnectionState> {
    use tdlib_rs::enums::ConnectionState as TdState;

    let Update::ConnectionState(update) = update else {
        return None;
    };
    Some(match update.state {
        TdState::WaitingForNetwork => ConnectionState::Offline,
        TdState::Connecting | TdState::ConnectingToProxy => ConnectionState::Connecting,
        TdState::Updating => ConnectionState::Updating,
        TdState::Ready => ConnectionState::Online,
    })
}

pub(super) fn link_chat(chat: tdlib_rs::enums::Chat) -> ConversationTarget {
    let tdlib_rs::enums::Chat::Chat(chat) = chat;
    ConversationTarget {
        chat_id: chat.id,
        message_id: None,
    }
}

pub(super) fn link_message(link: tdlib_rs::enums::MessageLinkInfo) -> Option<ConversationTarget> {
    let tdlib_rs::enums::MessageLinkInfo::MessageLinkInfo(link) = link;
    let message = link.message?;
    Some(ConversationTarget {
        chat_id: link.chat_id,
        message_id: Some(message.id),
    })
}

pub(super) fn link_invite(link: tdlib_rs::enums::ChatInviteLinkInfo) -> Option<ConversationTarget> {
    let tdlib_rs::enums::ChatInviteLinkInfo::ChatInviteLinkInfo(link) = link;
    (link.chat_id != 0).then_some(ConversationTarget {
        chat_id: link.chat_id,
        message_id: None,
    })
}

pub(super) fn profile_details(
    chat: &Chat,
    user: tdlib_rs::enums::User,
    full: tdlib_rs::enums::UserFullInfo,
) -> crate::domain::PeerDetails {
    let tdlib_rs::enums::User::User(user) = user;
    let tdlib_rs::enums::UserFullInfo::UserFullInfo(full) = full;
    let name = [user.first_name.trim(), user.last_name.trim()]
        .into_iter()
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let avatar = user
        .profile_photo
        .and_then(|photo| (photo.small.id > 0).then_some(photo.small.id));
    let description = full
        .bio
        .map(|bio| bio.text)
        .filter(|bio| !bio.trim().is_empty())
        .or_else(|| {
            full.bot_info
                .map(|info| info.short_description)
                .filter(|bio| !bio.trim().is_empty())
        });
    crate::domain::PeerDetails {
        name: if name.is_empty() {
            chat_title(chat)
        } else {
            name
        },
        username: user.usernames.and_then(|names| {
            names
                .active_usernames
                .into_iter()
                .find(|name| !name.is_empty())
        }),
        description,
        avatar_file_id: avatar.or_else(|| avatar_file_id(chat.photo.as_ref())),
        group: None,
    }
}

pub(super) fn basic_group_details(
    chat: &Chat,
    group: tdlib_rs::enums::BasicGroupFullInfo,
) -> crate::domain::PeerDetails {
    let tdlib_rs::enums::BasicGroupFullInfo::BasicGroupFullInfo(group) = group;
    group_details(
        chat,
        group.description,
        Some(group.members.len() as u32),
        true,
    )
}

pub(super) fn supergroup_details(
    chat: &Chat,
    group: tdlib_rs::enums::SupergroupFullInfo,
) -> crate::domain::PeerDetails {
    let tdlib_rs::enums::SupergroupFullInfo::SupergroupFullInfo(group) = group;
    group_details(
        chat,
        group.description,
        (group.member_count > 0).then_some(group.member_count as u32),
        group.can_get_members,
    )
}

fn group_details(
    chat: &Chat,
    description: String,
    member_count: Option<u32>,
    can_list_members: bool,
) -> crate::domain::PeerDetails {
    crate::domain::PeerDetails {
        name: chat_title(chat),
        avatar_file_id: avatar_file_id(chat.photo.as_ref()),
        description: (!description.trim().is_empty()).then_some(description),
        username: None,
        group: Some(crate::domain::GroupDetails {
            member_count,
            can_list_members,
        }),
    }
}

pub(super) fn user_id(user: tdlib_rs::enums::User) -> i64 {
    let tdlib_rs::enums::User::User(user) = user;
    user.id
}

pub(super) fn user_name(user: &tdlib_rs::types::User) -> String {
    let name = format!("{} {}", user.first_name, user.last_name);
    let name = name.trim();
    if name.is_empty() {
        "Unknown sender".into()
    } else {
        name.into()
    }
}

pub(super) fn chat_title(chat: &Chat) -> String {
    if chat.title.is_empty() {
        "Unknown sender".into()
    } else {
        chat.title.clone()
    }
}

pub(super) fn chat_update_id(update: &Update) -> Option<i64> {
    match update {
        Update::NewMessage(update) => Some(update.message.chat_id),
        Update::ChatTitle(update) => Some(update.chat_id),
        Update::ChatLastMessage(update) => Some(update.chat_id),
        Update::ChatPosition(update) => Some(update.chat_id),
        Update::ChatDraftMessage(update) => Some(update.chat_id),
        Update::ChatAddedToList(update) => Some(update.chat_id),
        Update::ChatRemovedFromList(update) => Some(update.chat_id),
        _ => None,
    }
}

pub(super) fn chat_list_change(
    chat: &Chat,
    account_user_id: Option<i64>,
    list: ChatList,
    open_chat: Option<i64>,
) -> Option<BackendEvent> {
    let summary = self::chat(chat, account_user_id, &td_chat_list(list));
    match summary {
        Some(summary) => Some(BackendEvent::ChatUpdated(list, summary)),
        None if open_chat == Some(chat.id) => Some(BackendEvent::OpenChatSummary(chat_summary(
            chat,
            account_user_id,
            0,
        ))),
        None => None,
    }
}

pub(super) fn chat_removed_from_list(update: &Update, list: ChatList) -> Option<i64> {
    let list = td_chat_list(list);
    let removed =
        |position: &tdlib_rs::types::ChatPosition| position.list == list && position.order == 0;
    match update {
        Update::ChatRemovedFromList(update) if update.chat_list == list => Some(update.chat_id),
        Update::ChatAddedToList(update)
            if matches!(
                (&list, &update.chat_list),
                (TdChatList::Main, TdChatList::Archive) | (TdChatList::Archive, TdChatList::Main)
            ) =>
        {
            Some(update.chat_id)
        }
        Update::ChatPosition(update) if removed(&update.position) => Some(update.chat_id),
        Update::ChatLastMessage(update) if update.positions.iter().any(removed) => {
            Some(update.chat_id)
        }
        Update::ChatDraftMessage(update) if update.positions.iter().any(removed) => {
            Some(update.chat_id)
        }
        _ => None,
    }
}

pub(super) fn authorization_state(update: &Update) -> Option<AuthorizationState> {
    let Update::AuthorizationState(update) = update else {
        return None;
    };

    Some(authorization_state_from_tdlib(&update.authorization_state))
}

pub(super) fn authorization_state_from_tdlib(state: &TdAuthorizationState) -> AuthorizationState {
    match state {
        TdAuthorizationState::WaitTdlibParameters => AuthorizationState::WaitTdlibParameters,
        TdAuthorizationState::WaitPhoneNumber => AuthorizationState::WaitPhoneNumber,
        TdAuthorizationState::WaitCode(_) => AuthorizationState::WaitCode,
        TdAuthorizationState::WaitPassword(_) => AuthorizationState::WaitPassword,
        TdAuthorizationState::WaitRegistration(_) => AuthorizationState::WaitRegistration,
        TdAuthorizationState::Ready => AuthorizationState::Ready,
        TdAuthorizationState::Closed => AuthorizationState::Closed,
        _ => AuthorizationState::Other,
    }
}

/// Converts TDLib's error text to a fixed, non-sensitive message for the login UI.
pub(super) fn authorization_error(message: String) -> String {
    match message.as_str() {
        "PHONE_NUMBER_INVALID" => "Enter a valid phone number.".into(),
        "PHONE_NUMBER_BANNED" => "This phone number can't be used to sign in.".into(),
        "PHONE_CODE_INVALID" => "The login code is incorrect. Try again.".into(),
        "PHONE_CODE_EXPIRED" => "The login code expired. Request a new one.".into(),
        "PASSWORD_HASH_INVALID" => "The 2FA password is incorrect. Try again.".into(),
        "FLOOD_WAIT" | "FLOOD" => "Too many attempts. Wait a while and try again.".into(),
        _ => "Telegram couldn't complete sign-in. Check your details and try again.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tdlib_rs::types::UpdateDeleteMessages;

    #[test]
    fn outgoing_document_uses_a_local_path_and_disables_media_conversion() {
        use tdlib_rs::enums::{InputFile, InputMessageContent};

        let InputMessageContent::InputMessageDocument(document) = outgoing_content(
            "Caption".into(),
            Some(&"/tmp/photo.jpg".to_owned().into()),
            None,
        ) else {
            panic!("expected a document");
        };
        assert!(
            matches!(document.document, InputFile::Local(file) if file.path == "/tmp/photo.jpg")
        );
        assert!(document.disable_content_type_detection);
        assert_eq!(document.caption.unwrap().text, "Caption");
    }

    #[test]
    fn outgoing_photo_carries_the_prepared_dimensions_and_caption() {
        use tdlib_rs::enums::{InputFile, InputMessageContent};

        let photo = LocalAttachment::from("/tmp/photo.jpg".to_owned());
        let InputMessageContent::InputMessagePhoto(photo) =
            outgoing_content("Caption".into(), Some(&photo), Some((800, 600)))
        else {
            panic!("expected a photo");
        };
        assert_eq!((photo.width, photo.height), (800, 600));
        assert_eq!(photo.caption.unwrap().text, "Caption");
        assert!(matches!(photo.photo, InputFile::Local(file) if file.path == "/tmp/photo.jpg"));
    }

    #[test]
    fn voice_notes_expose_only_playable_file_ids_and_keep_the_caption() {
        use tdlib_rs::types::{LocalFile, MessageVoiceNote, VoiceNote};

        let mut note = MessageVoiceNote {
            voice_note: VoiceNote {
                duration: 74,
                voice: File {
                    id: 3,
                    local: LocalFile {
                        is_downloading_completed: true,
                        ..LocalFile::default()
                    },
                    ..File::default()
                },
                ..VoiceNote::default()
            },
            ..MessageVoiceNote::default()
        };
        assert_eq!(
            preview_text(&MessageContent::MessageVoiceNote(note.clone())),
            "Voice message"
        );
        note.caption.text = "Caption".into();
        let content = MessageContent::MessageVoiceNote(note);
        assert_eq!(preview_text(&content), "Caption");
        for (protected, source) in [
            (false, Some(MediaViewSource::Voice { file_id: 3 })),
            (true, None),
        ] {
            let body = display_content(content.clone(), protected);
            let media = body.media.unwrap();
            assert_eq!(body.text, "Caption");
            assert_eq!(
                media.kind,
                MediaKind::Voice {
                    duration_seconds: 74
                }
            );
            assert_eq!(media.hidden, protected);
            assert_eq!(media.viewer, source);
            assert!(media.source.is_none());
        }
    }

    #[test]
    fn chat_photo_updates_use_the_small_variant_and_clear_removed_photos() {
        use tdlib_rs::types::{LocalFile, UpdateChatPhoto};

        let downloadable = |id| File {
            id,
            size: 4096,
            local: LocalFile {
                can_be_downloaded: true,
                ..LocalFile::default()
            },
            ..File::default()
        };
        let mut update = UpdateChatPhoto {
            chat_id: 22,
            photo: Some(ChatPhotoInfo {
                small: downloadable(1),
                big: downloadable(2),
                ..ChatPhotoInfo::default()
            }),
        };
        assert_eq!(
            message_change(Update::ChatPhoto(update.clone())),
            Some(BackendEvent::ChatAvatarChanged {
                chat_id: 22,
                file_id: Some(1)
            }),
        );
        update.photo = None;
        assert_eq!(
            message_change(Update::ChatPhoto(update)),
            Some(BackendEvent::ChatAvatarChanged {
                chat_id: 22,
                file_id: None
            }),
        );
    }

    #[test]
    fn photos_pick_a_bounded_variant_and_keep_spoilers_hidden() {
        use tdlib_rs::types::{LocalFile, MessagePhoto, Photo, PhotoSize};

        let variant = |id, edge, size| PhotoSize {
            width: edge,
            height: edge / 2,
            photo: File {
                id,
                size,
                local: LocalFile {
                    can_be_downloaded: true,
                    ..LocalFile::default()
                },
                ..File::default()
            },
            ..PhotoSize::default()
        };
        let mut photo = MessagePhoto {
            photo: Photo {
                sizes: vec![
                    variant(1, 90, 8_000),
                    variant(2, 320, 64_000),
                    variant(3, 640, 80_000),
                    variant(4, 300, 160_000),
                    variant(5, 2300, 80_000),
                    variant(6, 1600, 16 * 1024 * 1024),
                ],
                ..Photo::default()
            },
            caption: FormattedText {
                text: "Caption".into(),
                entities: Vec::new(),
            },
            show_caption_above_media: true,
            has_spoiler: false,
            is_secret: false,
        };
        let MessageBody {
            text: caption,
            is_text,
            media,
            ..
        } = display_content(MessageContent::MessagePhoto(photo.clone()), false);
        let media = media.unwrap();
        assert_eq!(caption, "Caption");
        assert!(!is_text);
        assert!(media.caption_above);
        assert_eq!(
            media.source,
            Some(MediaSource::Thumbnail {
                id: 2,
                format: MediaFormat::Jpeg
            })
        );

        assert_eq!(
            media.viewer,
            Some(MediaViewSource::Photo { file_id: Some(3) })
        );

        photo.has_spoiler = true;
        let MessageBody { media, .. } = display_content(MessageContent::MessagePhoto(photo), false);
        let media = media.unwrap();
        assert!(media.hidden);
        assert!(media.source.is_none());
        assert!(media.viewer.is_none());
    }

    #[test]
    fn gifs_use_the_inline_image_when_tdlib_only_has_an_mp4_thumbnail() {
        use tdlib_rs::types::{Animation, MessageAnimation};
        let MessageBody { media, .. } = display_content(
            MessageContent::MessageAnimation(MessageAnimation {
                animation: Animation {
                    thumbnail: Some(Thumbnail {
                        format: ThumbnailFormat::Mpeg4,
                        width: 160,
                        height: 90,
                        file: File::default(),
                    }),
                    minithumbnail: Some(Minithumbnail {
                        width: 16,
                        height: 9,
                        data: "YWJj".into(),
                    }),
                    duration: 2,
                    width: 160,
                    height: 90,
                    file_name: String::new(),
                    mime_type: "video/mp4".into(),
                    has_stickers: false,
                    animation: File::default(),
                },
                caption: FormattedText::default(),
                show_caption_above_media: false,
                has_spoiler: false,
                is_secret: false,
            }),
            false,
        );
        let media = media.unwrap();
        assert_eq!(media.kind, MediaKind::Gif);
        assert!(matches!(media.source, Some(MediaSource::InlineJpeg(_))));
    }

    #[test]
    fn video_prefers_a_bounded_cover_and_falls_back_to_static_thumbnails() {
        use tdlib_rs::types::{LocalFile, MessageVideo, PhotoSize, Video};

        let downloadable = |id| File {
            id,
            size: 8192,
            local: LocalFile {
                can_be_downloaded: true,
                ..LocalFile::default()
            },
            ..File::default()
        };
        let mut message = MessageVideo {
            video: Video {
                duration: 74,
                width: 1920,
                height: 1080,
                file_name: String::new(),
                mime_type: "video/mp4".into(),
                has_stickers: false,
                supports_streaming: true,
                minithumbnail: Some(Minithumbnail {
                    width: 32,
                    height: 18,
                    data: "YWJj".into(),
                }),
                thumbnail: Some(Thumbnail {
                    format: ThumbnailFormat::Jpeg,
                    width: 320,
                    height: 180,
                    file: downloadable(2),
                }),
                video: downloadable(3),
            },
            alternative_videos: Vec::new(),
            storyboards: Vec::new(),
            cover: Some(Photo {
                sizes: vec![PhotoSize {
                    width: 160,
                    height: 120,
                    photo: downloadable(1),
                    ..PhotoSize::default()
                }],
                ..Photo::default()
            }),
            start_timestamp: 0,
            caption: FormattedText {
                text: "Clip".into(),
                entities: Vec::new(),
            },
            show_caption_above_media: true,
            has_spoiler: false,
            is_secret: false,
        };
        let thumbnail = |id| {
            Some(MediaSource::Thumbnail {
                id,
                format: MediaFormat::Jpeg,
            })
        };
        let MessageBody {
            text: caption,
            is_text,
            media,
            ..
        } = display_content(MessageContent::MessageVideo(message.clone()), false);
        let media = media.unwrap();
        assert_eq!(caption, "Clip");
        assert!(!is_text);
        assert!(media.caption_above);
        assert_eq!(
            media.kind,
            MediaKind::Video {
                duration_seconds: 74
            }
        );
        assert_eq!((media.width, media.height), (160, 120));
        assert_eq!(media.source, thumbnail(1));
        assert_eq!(media.viewer, Some(MediaViewSource::Video { file_id: 3 }));
        assert_eq!(
            media.video,
            Some(VideoPreviewSource {
                animated_thumbnail: None,
                video_file: Some(3),
                width: 1920,
                height: 1080,
            })
        );

        message.cover.as_mut().unwrap().sizes[0].width = 640;
        let MessageBody { media, .. } =
            display_content(MessageContent::MessageVideo(message.clone()), false);
        assert_eq!(media.unwrap().source, thumbnail(2));

        message.video.thumbnail.as_mut().unwrap().format = ThumbnailFormat::Mpeg4;
        message.caption = FormattedText::default();
        assert_eq!(
            preview_text(&MessageContent::MessageVideo(message.clone())),
            "Video"
        );
        let MessageBody { media, .. } =
            display_content(MessageContent::MessageVideo(message.clone()), false);
        let media = media.unwrap();
        assert!(matches!(media.source, Some(MediaSource::InlineJpeg(_))));
        assert_eq!(media.video.unwrap().animated_thumbnail, Some(2));

        for (has_spoiler, is_secret, protected) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            message.has_spoiler = has_spoiler;
            message.is_secret = is_secret;
            let MessageBody { media, .. } =
                display_content(MessageContent::MessageVideo(message.clone()), protected);
            let media = media.unwrap();
            assert!(media.hidden);
            assert!(media.source.is_none());
            assert!(media.video.is_none());
            assert!(media.viewer.is_none());
        }
    }

    #[test]
    fn cache_eviction_is_not_a_message_deletion() {
        let update = UpdateDeleteMessages {
            chat_id: 10,
            message_ids: vec![2],
            is_permanent: false,
            from_cache: true,
        };
        assert!(message_change(Update::DeleteMessages(update.clone())).is_none());
        assert_eq!(
            message_change(Update::DeleteMessages(UpdateDeleteMessages {
                from_cache: false,
                ..update
            })),
            Some(BackendEvent::MessagesDeleted {
                chat_id: 10,
                message_ids: vec![2]
            }),
        );
    }

    fn entity(offset: i32, length: i32, kind: TextEntityType) -> TextEntity {
        TextEntity {
            offset,
            length,
            r#type: kind,
        }
    }

    #[test]
    fn utf16_offsets_keep_whole_unicode_scalars_and_drop_invalid_entities() {
        let text = "a🙂бz";
        let entities = [
            entity(3, 1, TextEntityType::Bold),
            entity(1, 2, TextEntityType::Underline),
            entity(2, 1, TextEntityType::Italic), // Starts inside the emoji.
            entity(0, 2, TextEntityType::Strikethrough), // Ends inside the emoji.
            entity(-1, 3, TextEntityType::Italic),
            entity(0, 0, TextEntityType::Url),
            entity(4, 2, TextEntityType::Code), // Beyond the UTF-16 length.
            entity(4, 1, TextEntityType::Mention), // Unsupported type.
        ];

        assert_eq!(
            &*text_runs(text, &entities),
            &[
                TextRun {
                    end: 1,
                    style: TextStyle::default()
                },
                TextRun {
                    end: "a🙂".len(),
                    style: TextStyle::UNDERLINE
                },
                TextRun {
                    end: "a🙂б".len(),
                    style: TextStyle::BOLD
                },
                TextRun {
                    end: text.len(),
                    style: TextStyle::default()
                },
            ]
        );
        assert!(text_runs(text, &entities[2..]).is_empty());
    }

    #[test]
    fn nested_entities_combine_and_a_crossing_range_is_ignored() {
        let entities = [
            entity(2, 2, TextEntityType::Italic),
            entity(1, 5, TextEntityType::Bold),
            entity(3, 4, TextEntityType::Strikethrough), // Crosses the enclosing spans.
        ];
        assert_eq!(
            &*text_runs("abcdefgh", &entities),
            &[
                TextRun {
                    end: 1,
                    style: TextStyle::default()
                },
                TextRun {
                    end: 2,
                    style: TextStyle::BOLD
                },
                TextRun {
                    end: 4,
                    style: TextStyle::BOLD.union(TextStyle::ITALIC)
                },
                TextRun {
                    end: 6,
                    style: TextStyle::BOLD
                },
                TextRun {
                    end: 8,
                    style: TextStyle::default()
                },
            ]
        );
    }

    #[test]
    fn tdlib_content_update_carries_preformatted_text_and_link_runs() {
        use tdlib_rs::types::{
            MessageText, TextEntityTypePreCode, TextEntityTypeTextUrl, UpdateMessageContent,
        };

        let text = "a\n  b link";
        let update = Update::MessageContent(UpdateMessageContent {
            chat_id: 17,
            message_id: 42,
            new_content: MessageContent::MessageText(MessageText {
                text: FormattedText {
                    text: text.into(),
                    entities: vec![
                        entity(
                            0,
                            5,
                            TextEntityType::PreCode(TextEntityTypePreCode {
                                language: "rust".into(),
                            }),
                        ),
                        entity(
                            6,
                            4,
                            TextEntityType::TextUrl(TextEntityTypeTextUrl {
                                url: "https://example.com".into(),
                            }),
                        ),
                    ],
                },
                link_preview: None,
                link_preview_options: None,
            }),
        });
        assert_eq!(
            message_change(update),
            Some(BackendEvent::MessageContentChanged {
                address: MessageAddress {
                    chat_id: 17,
                    message_id: 42
                },
                body: MessageBody {
                    text: text.into(),
                    text_runs: Box::new([
                        TextRun {
                            end: 5,
                            style: TextStyle::PRE
                        },
                        TextRun {
                            end: 6,
                            style: TextStyle::default()
                        },
                        TextRun {
                            end: 10,
                            style: TextStyle::LINK
                        },
                    ]),
                    links: Box::new([MessageLink {
                        start: 6,
                        end: 10,
                        target: ChatLink::Web("https://example.com".into()),
                    }]),
                    is_text: true,
                    media: None,
                },
            })
        );
    }

    #[test]
    fn link_ranges_use_utf16_offsets_and_keep_adjacent_targets_distinct() {
        use tdlib_rs::types::TextEntityTypeTextUrl;

        let entities = [
            entity(
                2,
                1,
                TextEntityType::TextUrl(TextEntityTypeTextUrl {
                    url: "example.org".into(),
                }),
            ),
            entity(
                3,
                1,
                TextEntityType::TextUrl(TextEntityTypeTextUrl {
                    url: "tg://resolve?domain=telegram".into(),
                }),
            ),
            entity(
                4,
                1,
                TextEntityType::TextUrl(TextEntityTypeTextUrl {
                    url: "file:///etc/passwd".into(),
                }),
            ),
        ];
        let (runs, links) = formatted_content("🙂abc", &entities, true);
        assert_eq!(
            runs.iter().map(|run| run.end).collect::<Vec<_>>(),
            [4, 5, 6, 7]
        );
        assert_eq!(
            &*links,
            &[
                MessageLink {
                    start: 4,
                    end: 5,
                    target: ChatLink::Web("https://example.org".into())
                },
                MessageLink {
                    start: 5,
                    end: 6,
                    target: ChatLink::Telegram("tg://resolve?domain=telegram".into())
                },
            ]
        );
        assert!(matches!(
            ChatLink::parse("https://t.me/telegram"),
            Some(ChatLink::Telegram(_))
        ));
        assert!(matches!(
            ChatLink::parse("https://t.me.example.org/telegram"),
            Some(ChatLink::Web(_))
        ));
    }

    #[test]
    fn formatted_preview_masks_spoilers_and_preserves_visible_unicode() {
        let formatted = FormattedText {
            text: "я 🙂x конец".into(),
            entities: vec![
                entity(2, 3, TextEntityType::Spoiler),
                entity(4, 1, TextEntityType::Bold),
            ],
        };
        assert_eq!(formatted_preview(&formatted), "я •• конец");
    }

    #[test]
    fn crossing_formatting_does_not_expose_a_spoiler_in_a_preview() {
        let formatted = FormattedText {
            text: "abcdef".into(),
            entities: vec![
                entity(0, 4, TextEntityType::Bold),
                entity(2, 4, TextEntityType::Spoiler),
            ],
        };
        assert_eq!(formatted_preview(&formatted), "••••••");
    }
}
