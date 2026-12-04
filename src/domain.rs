// Shared application types, independent of the backend and UI.

use std::{borrow::Cow, sync::Arc};

#[cfg(target_os = "linux")]
use std::{
    io,
    path::PathBuf,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};

/// Telegram authorization progress, independent of the selected backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorizationState {
    WaitTdlibParameters,
    WaitPhoneNumber,
    WaitCode,
    WaitPassword,
    WaitRegistration,
    Ready,
    Closed,
    Other,
}

impl AuthorizationState {
    /// Returns a stable, non-sensitive label for logs and status displays.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WaitTdlibParameters => "wait_tdlib_parameters",
            Self::WaitPhoneNumber => "wait_phone_number",
            Self::WaitCode => "wait_code",
            Self::WaitPassword => "wait_password",
            Self::WaitRegistration => "wait_registration",
            Self::Ready => "ready",
            Self::Closed => "closed",
            Self::Other => "other",
        }
    }
}

/// Current connectivity reported by the Telegram backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Offline,
    Connecting,
    Updating,
    Online,
}

/// An event emitted by the Telegram backend adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendEvent {
    AuthorizationChanged(AuthorizationState),
    ConnectionChanged(ConnectionState),
    /// A safe-to-display error from an authorization request.
    AuthorizationError(String),
    /// A chat in the selected list was added or updated.
    ChatUpdated(ChatList, ChatSummary),
    /// Folder tabs in account order, including the main list.
    ChatFoldersUpdated(Vec<ChatFolder>),
    /// What the account can send to the currently open chat.
    ChatSendPermissions {
        chat_id: i64,
        permissions: SendPermissions,
    },
    /// Telegram replaced or removed a chat's small avatar.
    ChatAvatarChanged {
        chat_id: i64,
        file_id: Option<i32>,
    },
    /// A ranked page of selected-list summaries from the backend.
    ChatPageLoaded {
        request_id: u64,
        offset: usize,
        next_offset: usize,
        next_after: Option<i64>,
        has_more: bool,
        chats: Vec<ChatSummary>,
    },
    /// A chat list page could not be loaded.
    ChatPageFailed {
        request_id: u64,
        message: String,
    },
    /// The backend lost some list updates and needs to refresh visible dialogs.
    ChatListInvalidated,
    /// A chat was removed from the selected list.
    ChatRemoved(ChatList, i64),
    /// TDLib's latest read boundary and unread count for a chat.
    ChatInboxRead {
        chat_id: i64,
        last_read_message_id: i64,
        unread_count: u32,
    },
    /// TDLib advanced the read boundary for outgoing messages.
    ChatOutboxRead {
        chat_id: i64,
        last_read_message_id: i64,
    },
    /// TDLib accepted or rejected a viewed-message notification.
    ReadReceiptFinished {
        request_id: u64,
        accepted: bool,
    },
    /// The requested chat history was loaded.
    ChatHistoryLoaded {
        chat_id: i64,
        request_id: u64,
        messages: Vec<ChatMessage>,
        has_older_messages: bool,
    },
    /// Metadata for the opened chat, including chats outside the current sidebar.
    OpenChatSummary(ChatSummary),
    /// Information requested for the open conversation header.
    PeerDetailsLoaded {
        address: i64,
        request_id: u64,
        result: Result<PeerDetails, &'static str>,
    },
    /// A page of names visible to the current user in a group.
    GroupMembersLoaded {
        chat_id: i64,
        request_id: u64,
        result: Result<GroupMembersPage, &'static str>,
    },
    /// Confirmed notification override on a chat.
    ChatMuteChanged {
        chat_id: i64,
        mute: Option<MuteUntil>,
    },
    /// Account-wide notification setting for a chat category.
    ScopeMuteChanged(NotificationScope, MuteUntil),
    /// A timed mute may have expired.
    MuteDeadlineReached(i64),
    /// Result of a mutation requested from the chat menu.
    ChatActionFinished {
        chat_id: i64,
        request_id: u64,
        result: Result<(), &'static str>,
    },
    /// Identity of the authorized account for account-local preferences.
    AccountIdentified(i64),
    /// A snapshot from TDLib or a change from another Telegram client.
    ChatDraft {
        chat_id: i64,
        request: Option<u64>,
        draft: Option<ChatDraft>,
    },
    /// Whether TDLib accepted the submitted text draft.
    DraftSynced {
        chat_id: i64,
        revision: u64,
        accepted: bool,
    },
    /// A bounded history window ending at a message selected for navigation.
    LocatedHistory {
        request: HistoryLocation,
        result: Result<HistoryWindow, &'static str>,
    },
    /// A page of search results for a particular query.
    SearchFinished {
        request_id: u64,
        result: Result<SearchPage, &'static str>,
    },
    /// A history page was loaded for the active chat.
    HistoryPageLoaded {
        request_id: u64,
        messages: Vec<ChatMessage>,
        has_more: bool,
    },
    /// Loading a history page failed with a safe-to-display message.
    HistoryPageFailed {
        request_id: u64,
        message: String,
    },
    /// An incoming message with the effective notification settings.
    NotificationCandidate {
        address: MessageAddress,
        title: String,
        muted: bool,
        last_read_message_id: i64,
    },
    /// A newly received or sent message in a chat.
    NewMessage {
        chat_id: i64,
        message: ChatMessage,
    },
    /// Telegram replaced a temporary outgoing message with its final row.
    MessageSendResolved {
        chat_id: i64,
        old_message_id: i64,
        local_message_id: Option<i64>,
        message: Box<ChatMessage>,
    },
    /// Telegram rejected an outgoing message before accepting it for delivery.
    MessageSendRejected {
        chat_id: i64,
        message_id: i64,
        reason: SendFailure,
    },
    /// Current pinned message changed on Telegram.
    MessagePinChanged {
        address: MessageAddress,
        pinned: bool,
    },
    /// An operation requested from the message context menu finished.
    MessagePinFinished {
        request_id: u64,
        result: Result<(), String>,
    },
    /// The newest pinned message for the open conversation.
    PinnedBannerLoaded {
        chat_id: i64,
        request_id: u64,
        message: Option<PinnedEntry>,
    },
    /// A bounded page of pinned messages.
    PinnedPageLoaded {
        chat_id: i64,
        request_id: u64,
        result: Result<PinnedPage, &'static str>,
    },
    /// Permissions for the message whose context menu was opened.
    MessageActionsLoaded {
        request_id: u64,
        result: Result<MessageActions, String>,
    },
    /// Telegram finished a requested edit or deletion.
    MessageMutationFinished {
        request_id: u64,
        result: Result<(), String>,
    },
    /// Available reactions for the message being inspected.
    ReactionChoicesLoaded {
        request_id: u64,
        result: Result<Box<[ReactionKind]>, String>,
    },
    /// Installed regular sticker packs.
    StickerPacks {
        request_id: u64,
        result: Result<Box<[StickerPack]>, &'static str>,
    },
    /// Stickers in the pack selected in the composer.
    StickerPackLoaded {
        request_id: u64,
        result: Result<Box<[StickerChoice]>, &'static str>,
    },
    /// Installed regular packs changed.
    InstalledStickersChanged,
    /// The result of adding or removing a reaction.
    ReactionFinished {
        request_id: u64,
        result: Result<(), String>,
    },
    /// The available reactions in a chat changed.
    ChatReactionChoicesChanged(i64),
    /// Updated reactions for a message, including changes from another device.
    MessageReactionsChanged {
        address: MessageAddress,
        reactions: Box<[MessageReaction]>,
    },
    /// The display content of a message changed on Telegram.
    MessageContentChanged {
        address: MessageAddress,
        body: MessageBody,
    },
    /// The chat or message behind a Telegram link was looked up.
    LinkResolved {
        request_id: u64,
        result: Result<ConversationTarget, &'static str>,
    },
    /// A requested preview finished downloading and decoding.
    MediaPreviewLoaded {
        request_id: u64,
        pixels: Option<MediaPixels>,
    },
    /// A bounded sequence of frames for inline video playback.
    VideoPreviewLoaded {
        request_id: u64,
        frames: Vec<MediaPixels>,
    },
    /// The requested media is transferring or has opened in the player.
    MediaViewProgress {
        request_id: u64,
        progress: MediaViewProgress,
    },
    /// A photo is ready, the video player closed, or opening failed.
    MediaViewFinished {
        request_id: u64,
        result: Result<Option<MediaPixels>, &'static str>,
    },
    /// Progress of an explicitly requested document download.
    DocumentProgress {
        request_id: u64,
        progress: DownloadProgress,
    },
    /// A document was saved, cancelled, or could not be saved.
    DocumentFinished {
        request_id: u64,
        result: Result<(), &'static str>,
    },
    /// Telegram marked a message as edited.
    MessageEdited(MessageAddress),
    /// Messages were deleted or became inaccessible.
    MessagesDeleted {
        chat_id: i64,
        message_ids: Vec<i64>,
    },
    /// A bounded batch of previews resolved for the active conversation.
    ReplyPreviewsLoaded {
        chat_id: i64,
        previews: Vec<(i64, Option<MessagePreview>)>,
    },
    /// Telegram confirmed a forward or rejected it.
    ForwardFinished {
        result: Result<(), String>,
        discarded_message: Option<(i64, i64)>,
    },
    /// A chat history request failed with a safe-to-display message.
    ChatHistoryError {
        chat_id: i64,
        request_id: u64,
        message: String,
    },
}

/// The target and identity of a history navigation request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryLocation {
    pub address: MessageAddress,
    pub request_id: u64,
}

/// Messages and pagination edges around a navigation target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryWindow {
    pub messages: Vec<ChatMessage>,
    pub has_older: bool,
    pub has_newer: bool,
}

/// The message search scope selected in the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchScope {
    Global,
    Chat(i64),
}

/// Opaque continuation returned by the backend for a message search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchCursor {
    Global(String),
    Chat(i64),
}

/// An active query for a single bounded page.
#[derive(Debug, Clone)]
pub(crate) struct SearchRequest {
    pub id: u64,
    pub scope: SearchScope,
    pub query: String,
    pub cursor: Option<SearchCursor>,
}

/// A chat or message that can be selected from search results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub chat_id: i64,
    pub message_id: Option<i64>,
    pub chat_title: Box<str>,
    pub snippet: Option<Box<str>>,
}

/// The visible page of search matches and its continuation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchPage {
    pub hits: Vec<SearchHit>,
    pub next: Option<SearchCursor>,
    pub chats_unavailable: bool,
    pub messages_unavailable: bool,
}

/// A list of chats available as a sidebar tab.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ChatList {
    #[default]
    Main,
    Archive,
    Folder(i32),
}

/// A sidebar tab with its account-defined display name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatFolder {
    pub list: ChatList,
    pub title: Box<str>,
}

/// Describes a ranked range of chats requested by the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChatPageQuery {
    pub list: ChatList,
    pub request_id: u64,
    pub offset: usize,
    pub limit: usize,
    pub anchor: Option<ChatPageAnchor>,
    pub load_missing: bool,
}

/// Locates a chat page next to a known dialog in the live ordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChatPageAnchor {
    Before(i64),
    After(i64),
}

/// The side of the current message window to fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HistoryEdge {
    Older,
    Newer,
}

pub(crate) const MAX_PENDING_SENDS: usize = 32;

/// Whether the account can post text messages and documents in a chat.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SendPermissions {
    pub text: bool,
    pub documents: bool,
    pub photos: bool,
    pub stickers: bool,
    pub voice: bool,
}

/// Text from TDLib's saved composer draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatDraft {
    pub text: String,
    pub date: i32,
}

/// An outgoing message with a temporary ID and an optional local document path.
pub(crate) struct OutgoingMessage {
    pub local_id: i64,
    pub text: String,
    pub document: Option<LocalAttachment>,
    pub photo_dimensions: Option<(u32, u32)>,
    pub sticker: Option<StickerChoice>,
    pub voice: Option<VoiceClip>,
}

/// Installed sticker pack summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickerPack {
    pub id: i64,
    pub title: Box<str>,
}

/// A sendable sticker and its optional static image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickerChoice {
    pub file_id: i32,
    pub width: i32,
    pub height: i32,
    pub emoji: Box<str>,
    pub preview: Option<MediaSource>,
}

/// An encoded voice note and the lease on its private file.
#[derive(Debug, Clone)]
pub(crate) struct VoiceClip {
    pub file: LocalAttachment,
    pub seconds: u32,
}

/// Progress and completion of a single microphone capture.
#[derive(Debug, Clone)]
pub(crate) enum VoiceCapture {
    Elapsed(u32),
    Finished(Result<VoiceClip, &'static str>),
}

/// A selected document and, for clipboard images, a lease on its private file.
#[derive(Debug, Clone)]
pub(crate) struct LocalAttachment {
    path: String,
    #[cfg(target_os = "linux")]
    staged: Option<Arc<StagedImage>>,
}

impl From<String> for LocalAttachment {
    fn from(path: String) -> Self {
        Self {
            path,
            #[cfg(target_os = "linux")]
            staged: None,
        }
    }
}

impl LocalAttachment {
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn name(&self) -> &str {
        std::path::Path::new(&self.path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Document")
    }

    pub(crate) fn is_staged(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.staged.is_some()
        }
        #[cfg(not(target_os = "linux"))]
        false
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn stage_png(bytes: &[u8]) -> io::Result<Self> {
        Self::stage_image(bytes, "clipboard.png", &STAGED_IMAGES)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn stage_jpeg(bytes: &[u8]) -> io::Result<Self> {
        Self::stage_image(bytes, "photo.jpg", &STAGED_PHOTOS)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn stage_voice() -> io::Result<Self> {
        Self::stage_image(&[], "voice.ogg", &STAGED_VOICE)
    }

    #[cfg(target_os = "linux")]
    fn stage_image(
        bytes: &[u8],
        name: &'static str,
        slots: &'static AtomicUsize,
    ) -> io::Result<Self> {
        use std::{
            fs::{DirBuilder, OpenOptions},
            hash::{BuildHasher, RandomState},
            io::Write,
            os::unix::fs::{DirBuilderExt, OpenOptionsExt},
        };

        const MAX_STAGED_IMAGES: usize = 8;
        let cleanup = image_cleanup_worker()?;
        let temp_dir = std::path::absolute(std::env::temp_dir())?;
        slots
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                (count < MAX_STAGED_IMAGES).then_some(count + 1)
            })
            .map_err(|_| io::Error::from(io::ErrorKind::WouldBlock))?;
        let directory = temp_dir.join(format!(
            "ticed-clipboard-{:016x}",
            RandomState::new().hash_one(())
        ));
        if let Err(error) = DirBuilder::new().mode(0o700).create(&directory) {
            slots.fetch_sub(1, Ordering::Relaxed);
            return Err(error);
        }
        let file = Arc::new(StagedImage {
            directory,
            name,
            slots,
            cleanup,
        });
        let path = file.directory.join(name);
        let path_string = path
            .to_str()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?
            .to_owned();
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(path)?
            .write_all(bytes)?;
        Ok(Self {
            path: path_string,
            staged: Some(file),
        })
    }
}

#[cfg(target_os = "linux")]
static STAGED_IMAGES: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_os = "linux")]
static STAGED_PHOTOS: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_os = "linux")]
static STAGED_VOICE: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_os = "linux")]
static IMAGE_CLEANUP: OnceLock<Option<mpsc::Sender<ImageCleanup>>> = OnceLock::new();

#[cfg(target_os = "linux")]
enum ImageCleanup {
    Remove(PathBuf, &'static str, &'static AtomicUsize),
    Flush(mpsc::Sender<()>),
}

#[derive(Debug)]
#[cfg(target_os = "linux")]
struct StagedImage {
    directory: PathBuf,
    name: &'static str,
    slots: &'static AtomicUsize,
    cleanup: &'static mpsc::Sender<ImageCleanup>,
}

#[cfg(target_os = "linux")]
impl Drop for StagedImage {
    fn drop(&mut self) {
        let _ = self.cleanup.send(ImageCleanup::Remove(
            std::mem::take(&mut self.directory),
            self.name,
            self.slots,
        ));
    }
}

#[cfg(target_os = "linux")]
fn image_cleanup_worker() -> io::Result<&'static mpsc::Sender<ImageCleanup>> {
    IMAGE_CLEANUP
        .get_or_init(|| {
            let (sender, receiver) = mpsc::channel();
            std::thread::Builder::new()
                .name("clipboard-cleanup".into())
                .spawn(move || {
                    for job in receiver {
                        match job {
                            ImageCleanup::Remove(directory, name, slots) => {
                                let _ = std::fs::remove_file(directory.join(name));
                                let _ = std::fs::remove_dir(directory);
                                slots.fetch_sub(1, Ordering::Relaxed);
                            }
                            ImageCleanup::Flush(done) => {
                                let _ = done.send(());
                            }
                        }
                    }
                })
                .ok()?;
            Some(sender)
        })
        .as_ref()
        .ok_or_else(|| io::Error::other("could not start clipboard cleanup"))
}

pub(crate) fn flush_clipboard_cleanup() {
    #[cfg(target_os = "linux")]
    if let Some(Some(worker)) = IMAGE_CLEANUP.get() {
        let (done, wait) = mpsc::channel();
        if worker.send(ImageCleanup::Flush(done)).is_ok() {
            let _ = wait.recv_timeout(std::time::Duration::from_secs(1));
        }
    }
}

/// Identifies a message within its chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageAddress {
    pub chat_id: i64,
    pub message_id: i64,
}

/// Actions Telegram currently allows for a message.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MessageActions {
    pub can_edit: bool,
    pub can_pin: bool,
    pub can_delete_for_self: bool,
    pub can_delete_for_everyone: bool,
}

/// The recipients for whom a message should be deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteScope {
    ForSelf,
    ForEveryone,
}

/// A request to inspect or change a message.
pub enum MessageAction {
    Inspect,
    Edit(String),
    Delete(DeleteScope),
    InspectReactions,
    Pin(bool),
    SetReaction { kind: ReactionKind, add: bool },
}

/// Telegram's identity for a reaction, independent of its presentation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ReactionKind {
    Emoji(Box<str>),
    CustomEmoji(i64),
    Paid,
}

impl ReactionKind {
    pub(crate) fn glyph(&self) -> &str {
        match self {
            Self::Emoji(emoji) => emoji,
            Self::CustomEmoji(_) => "✦",
            Self::Paid => "⭐",
        }
    }
}

/// A reaction displayed on a history row.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MessageReaction {
    pub kind: ReactionKind,
    pub count: u32,
    pub chosen: bool,
}

/// Formatting flags that can apply to the same piece of message text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TextStyle(u8);

impl TextStyle {
    pub const BOLD: Self = Self(1 << 0);
    pub const ITALIC: Self = Self(1 << 1);
    pub const UNDERLINE: Self = Self(1 << 2);
    pub const STRIKETHROUGH: Self = Self(1 << 3);
    pub const CODE: Self = Self(1 << 4);
    pub const PRE: Self = Self(1 << 5);
    pub const LINK: Self = Self(1 << 6);
    pub const SPOILER: Self = Self(1 << 7);

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// A contiguous UTF-8 text segment. Its start is zero or the end of the previous segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextRun {
    pub end: usize,
    pub style: TextStyle,
}

pub(crate) const MEDIA_MAX_EDGE: u32 = 320;
pub(crate) const MEDIA_MAX_FILE_BYTES: u64 = 128 * 1024;
pub(crate) const MEDIA_MAX_INLINE_BYTES: usize = 4096;
pub(crate) const MEDIA_VISIBLE_LIMIT: usize = 12;
pub(crate) const AVATAR_VISIBLE_LIMIT: usize = 24;
pub(crate) const VIEW_PHOTO_MAX_EDGE: u32 = 2048;
pub(crate) const VIEW_PHOTO_MAX_BYTES: u64 = 12 * 1024 * 1024;
pub(crate) const VIDEO_PREVIEW_FPS: u32 = 8;
pub(crate) const VIDEO_PREVIEW_THUMBNAIL_BYTES: u64 = 512 * 1024;
pub(crate) const VIDEO_PREVIEW_PREFIX_BYTES: u64 = 2 * 1024 * 1024;

/// The static image format of a remote thumbnail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaFormat {
    Jpeg,
    Webp,
}

/// Where an eligible preview image can be obtained.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MediaSource {
    Thumbnail { id: i32, format: MediaFormat },
    InlineJpeg(Arc<str>),
}

/// The chat attachment represented by a static preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Photo,
    Gif,
    Video { duration_seconds: u32 },
    Voice { duration_seconds: u32 },
    Sticker,
    Document,
}

impl MediaKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Photo => "Photo",
            Self::Gif => "GIF",
            Self::Video { .. } => "Video",
            Self::Voice { .. } => "Voice message",
            Self::Sticker => "Sticker",
            Self::Document => "Document",
        }
    }
}

/// TDLib-independent references to a short animation or the start of a video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VideoPreviewSource {
    pub animated_thumbnail: Option<i32>,
    pub video_file: Option<i32>,
    pub width: u32,
    pub height: u32,
}

/// An attachment selected for viewing or playback from the conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaViewSource {
    Photo { file_id: Option<i32> },
    Video { file_id: i32 },
    Voice { file_id: i32 },
}

impl MediaViewSource {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Photo { .. } => "Photo",
            Self::Video { .. } => "Video",
            Self::Voice { .. } => "Voice message",
        }
    }
}

/// Progress of loading an attachment selected by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaViewProgress {
    Downloading { downloaded: u64, total: Option<u64> },
    Playing,
}

/// Desired state of the active video, with an identifier for each seek.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct VideoControls {
    pub paused: bool,
    pub seek: Option<(u64, u64)>,
}

/// Playback position and state reported by the video player.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct VideoTimeline {
    pub position_ms: u64,
    pub duration_ms: u64,
    pub paused: bool,
    pub ended: bool,
}

/// The latest video frame and playback position for the media viewer.
#[derive(Debug, Clone, Default)]
pub(crate) struct VideoUpdate {
    pub frame: Option<MediaPixels>,
    pub frame_number: u64,
    pub timeline: VideoTimeline,
}

/// The display geometry and optional image source of a chat attachment.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MediaPreview {
    pub kind: MediaKind,
    pub width: u32,
    pub height: u32,
    pub hidden: bool,
    pub caption_above: bool,
    pub source: Option<MediaSource>,
    pub video: Option<VideoPreviewSource>,
    pub viewer: Option<MediaViewSource>,
    pub document: Option<Box<Document>>,
}

/// Metadata for a document that can be saved on explicit request.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Document {
    pub file_id: Option<i32>,
    pub name: Box<str>,
    pub size: Option<u64>,
}

impl MediaPreview {
    pub(crate) fn document(document: Document) -> Self {
        Self {
            kind: MediaKind::Document,
            width: 4,
            height: 3,
            hidden: false,
            caption_above: false,
            source: None,
            video: None,
            viewer: None,
            document: Some(Box::new(document)),
        }
    }
}

/// The byte count reported for a file transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// Bounded decoded RGBA data ready for the renderer.
#[derive(Clone, PartialEq, Eq)]
pub struct MediaPixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

impl AsRef<[u8]> for MediaPixels {
    fn as_ref(&self) -> &[u8] {
        &self.rgba
    }
}

impl std::fmt::Debug for MediaPixels {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MediaPixels")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// The delivery status of an outgoing message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SendStatus {
    Sending,
    #[default]
    Sent,
    Failed(SendFailure),
}

/// A display-safe reason an outgoing message did not reach Telegram.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SendFailure {
    QueueFull,
    WorkerUnavailable,
    Unconfirmed,
    SignInRequired,
    PostingForbidden,
    RateLimited,
    ServiceUnavailable,
    Rejected,
}

impl SendFailure {
    pub const fn label(self) -> &'static str {
        match self {
            Self::QueueFull => "Message queue is full",
            Self::WorkerUnavailable => "Telegram worker is unavailable",
            Self::Unconfirmed => "Delivery could not be confirmed",
            Self::SignInRequired => "Sign-in required",
            Self::PostingForbidden => "Posting is not allowed",
            Self::RateLimited => "Telegram is limiting sends",
            Self::ServiceUnavailable => "Telegram is temporarily unavailable",
            Self::Rejected => "Telegram rejected the message",
        }
    }
}

/// The conversation and optional message opened by a navigation action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConversationTarget {
    pub chat_id: i64,
    pub message_id: Option<i64>,
}

/// A URL target accepted from a Telegram text entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatLink {
    Web(Box<str>),
    Telegram(Box<str>),
}

impl ChatLink {
    pub(crate) fn parse(url: &str) -> Option<Self> {
        let url = url.trim();
        if url.is_empty()
            || url
                .chars()
                .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '\\')
        {
            return None;
        }
        let explicit_scheme = url
            .split_once("://")
            .filter(|(scheme, _)| !scheme.contains(['/', '?', '#']));
        let (address, absolute) = if let Some((scheme, address)) = explicit_scheme {
            if scheme.eq_ignore_ascii_case("tg") {
                return (!address.is_empty()).then(|| Self::Telegram(url.into()));
            }
            if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
                return None;
            }
            (address, true)
        } else {
            (url, false)
        };
        let authority = address.split(['/', '?', '#']).next()?;
        let authority = authority.rsplit('@').next()?;
        let host = if let Some(ipv6) = authority.strip_prefix('[') {
            let (ip, port) = ipv6.split_once(']')?;
            ip.parse::<std::net::Ipv6Addr>().ok()?;
            if !port.is_empty() {
                port.strip_prefix(':')?.parse::<u16>().ok()?;
            }
            ip
        } else {
            let host = if let Some((host, port)) = authority.split_once(':') {
                port.parse::<u16>().ok()?;
                host
            } else {
                authority
            };
            if host.is_empty()
                || (!absolute && !host.contains('.'))
                || !host
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || matches!(ch, '.' | '-' | '_'))
            {
                return None;
            }
            host
        };
        let normalized = if absolute {
            url.into()
        } else {
            format!("https://{url}").into()
        };
        let host = host.trim_end_matches('.');
        if ["t.me", "telegram.me", "telegram.dog"]
            .iter()
            .any(|telegram| host.eq_ignore_ascii_case(telegram))
        {
            Some(Self::Telegram(normalized))
        } else {
            Some(Self::Web(normalized))
        }
    }
}

/// A clickable byte range and the link it opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageLink {
    pub start: usize,
    pub end: usize,
    pub target: ChatLink,
}

impl MessageLink {
    pub(crate) fn hidden(&self, runs: &[TextRun]) -> bool {
        let mut start = 0;
        for run in runs {
            if start >= self.end {
                break;
            }
            if run.end > self.start && run.style.contains(TextStyle::SPOILER) {
                return true;
            }
            start = run.end;
        }
        false
    }
}

/// The text and attachments shared by new and edited messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageBody {
    pub text: String,
    pub text_runs: Box<[TextRun]>,
    pub links: Box<[MessageLink]>,
    pub is_text: bool,
    pub media: Option<MediaPreview>,
}

/// Stable sender identity within a Telegram message history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SenderId {
    User(i64),
    Chat(i64),
}

/// A short pinned message summary suitable for the banner or a selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedEntry {
    pub id: i64,
    pub text: Box<str>,
}

/// One page of confirmed message pins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedPage {
    pub entries: Box<[PinnedEntry]>,
    pub next: Option<i64>,
}

/// A message row with backend-independent display text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub id: i64,
    pub date: i32,
    pub sender_name: String,
    pub sender_id: Option<SenderId>,
    pub text: String,
    /// Empty for plain text. Otherwise covers the full text in byte order.
    pub text_runs: Box<[TextRun]>,
    pub links: Box<[MessageLink]>,
    pub is_outgoing: bool,
    pub send_status: SendStatus,
    pub can_reference: bool,
    pub is_text: bool,
    pub media: Option<MediaPreview>,
    pub media_protected: bool,
    pub can_save: bool,
    pub is_edited: bool,
    pub spoilers_revealed: bool,
    pub reply: Option<Box<MessageReply>>,
    pub forwarded_from: Option<Box<str>>,
    pub reactions: Box<[MessageReaction]>,
    pub is_pinned: bool,
}

impl ChatMessage {
    /// Returns the caption or media label for compact conversation previews.
    pub fn snippet(&self) -> Box<str> {
        MessagePreview::content_snippet(&self.text, &self.text_runs, self.media.as_ref())
    }

    /// Returns the sender and snippet used when replying to this message.
    pub fn reply_preview(&self) -> MessagePreview {
        MessagePreview {
            sender_name: Some(MessagePreview::snippet(&self.sender_name)),
            text: self.snippet(),
        }
    }
}

/// Replaces hidden characters while keeping whitespace and line breaks.
pub fn spoiler_mask(fragment: &str) -> String {
    masked_characters(fragment).collect()
}

fn masked_characters(fragment: &str) -> impl Iterator<Item = char> + '_ {
    fragment
        .chars()
        .map(|ch| if ch.is_whitespace() { ch } else { '•' })
}

/// Masks all spoilers in a preview regardless of their state in the history.
pub fn conceal_spoilers<'a>(text: &'a str, runs: &[TextRun]) -> Cow<'a, str> {
    if !runs
        .iter()
        .any(|run| run.style.contains(TextStyle::SPOILER))
    {
        return Cow::Borrowed(text);
    }
    let mut masked = String::new();
    let mut start = 0;
    for run in runs {
        let Some(fragment) = text.get(start..run.end) else {
            return Cow::Borrowed("•••");
        };
        if run.style.contains(TextStyle::SPOILER) {
            masked.extend(masked_characters(fragment));
        } else {
            masked.push_str(fragment);
        }
        start = run.end;
    }
    if start != text.len() {
        return Cow::Borrowed("•••");
    }
    Cow::Owned(masked)
}

/// The address and display data of a reply's original message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageReply {
    pub chat_id: i64,
    pub message_id: i64,
    pub quote: Option<Box<str>>,
    pub preview: Option<MessagePreview>,
}

/// Bounded, single-line text displayed for a referenced message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagePreview {
    pub sender_name: Option<Box<str>>,
    pub text: Box<str>,
}

impl MessagePreview {
    pub fn from_text(sender_name: &str, text: &str, runs: &[TextRun]) -> Self {
        Self {
            sender_name: Some(Self::snippet(sender_name)),
            text: Self::message_snippet(text, runs),
        }
    }

    pub fn content_snippet(text: &str, runs: &[TextRun], media: Option<&MediaPreview>) -> Box<str> {
        if text.trim().is_empty()
            && let Some(media) = media
        {
            return media.kind.label().into();
        }
        Self::message_snippet(text, runs)
    }

    pub fn message_snippet(text: &str, runs: &[TextRun]) -> Box<str> {
        Self::snippet(&conceal_spoilers(text, runs))
    }

    pub fn snippet(text: &str) -> Box<str> {
        const MAX_CHARS: usize = 100;
        let mut snippet = String::new();
        let mut chars = text.trim().chars();
        for ch in chars.by_ref().take(MAX_CHARS) {
            snippet.push(if ch.is_whitespace() { ' ' } else { ch });
        }
        if chars.next().is_some() {
            snippet.push('…');
        }
        snippet.into_boxed_str()
    }
}

impl MessageReply {
    pub fn display_text(&self) -> &str {
        self.quote
            .as_deref()
            .or_else(|| self.preview.as_ref().map(|preview| preview.text.as_ref()))
            .unwrap_or("Loading original message…")
    }

    pub fn resolve(&mut self, preview: Option<MessagePreview>) {
        let mut preview = preview.unwrap_or_else(|| MessagePreview {
            sender_name: None,
            text: "Original message unavailable".into(),
        });
        if self.quote.is_some() {
            preview.text = Box::default();
        }
        self.preview = Some(preview);
    }
}

/// The conversation category as shown in the main list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatKind {
    Private,
    Group,
    Channel,
}

impl ChatKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Private => "Private",
            Self::Group => "Group",
            Self::Channel => "Channel",
        }
    }
}

/// Display data for a conversation's profile panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerDetails {
    pub name: String,
    pub username: Option<String>,
    pub description: Option<String>,
    pub avatar_file_id: Option<i32>,
    pub group: Option<GroupDetails>,
}

/// Group attributes subject to Telegram's membership visibility rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupDetails {
    pub member_count: Option<u32>,
    pub can_list_members: bool,
}

/// Bounded page of group member names in Telegram's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupMembersPage {
    pub offset: i32,
    pub next: Option<i32>,
    pub names: Box<[String]>,
}

pub(crate) const GROUP_PAGE_SIZE: i32 = 24;

/// A requested change to a chat's Telegram settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChatAction {
    Pin { list: ChatList, pinned: bool },
    MoveTo(ChatList),
    Mute(MuteAction),
}

/// Notification settings inherited by a chat when it has no override.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NotificationScope {
    #[default]
    Private,
    Group,
    Channel,
}

impl NotificationScope {
    pub(crate) const ALL: [Self; 3] = [Self::Private, Self::Group, Self::Channel];

    pub(crate) const fn index(self) -> usize {
        self as usize
    }
}

/// Effective mute state for a chat or an inherited scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MuteUntil {
    Unmuted,
    Until(i64),
    Forever,
}

impl MuteUntil {
    pub(crate) fn active_at(self, now: i64) -> bool {
        match self {
            Self::Unmuted => false,
            Self::Until(until) => until > now,
            Self::Forever => true,
        }
    }

    pub(crate) fn deadline(self) -> Option<i64> {
        match self {
            Self::Until(until) => Some(until),
            _ => None,
        }
    }
}

/// Notification override plus the scope used for inherited mutes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChatNotifications {
    pub scope: NotificationScope,
    pub mute: Option<MuteUntil>,
}

/// Mute selection from the chat menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MuteAction {
    Unmute,
    For(i32),
    Forever,
    Inherit,
}

/// The small amount of chat data needed to render one main-list row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSummary {
    pub id: i64,
    pub is_saved_messages: bool,
    pub kind: ChatKind,
    pub title: String,
    pub avatar_file_id: Option<i32>,
    pub last_message_id: Option<i64>,
    pub last_message_date: Option<i32>,
    pub last_message_is_outgoing: bool,
    pub last_message_preview: String,
    pub unread_count: u32,
    pub last_read_inbox_message_id: i64,
    /// Read boundary in a private chat with another user. Zero means none read.
    pub last_read_outbox_message_id: Option<i64>,
    pub position: i64,
    pub is_pinned: bool,
    pub is_archived: bool,
    pub notifications: ChatNotifications,
    pub can_receive_forwards: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_is_single_line_and_truncates_at_character_boundaries() {
        let text = format!("  one\ntwo {}  ", "я".repeat(101));
        let preview = MessagePreview::from_text(" Anna ", &text, &[]);

        assert_eq!(preview.sender_name.as_deref(), Some("Anna"));
        assert_eq!(preview.text.chars().count(), 101);
        assert!(preview.text.starts_with("one two "));
        assert!(preview.text.ends_with("я…"));
    }
}
