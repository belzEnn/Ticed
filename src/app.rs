// Application state and update logic.

mod drafts;
pub(crate) use drafts::Store as DraftStore;

use iced::widget::{image, text_editor};
use iced::{
    Event, Point, Subscription, Task, event,
    futures::stream,
    keyboard::{self, key::Named},
    mouse, window,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, watch};

use crate::domain::{MuteAction, MuteUntil, VoiceCapture, VoiceClip};
use crate::{
    domain::{
        AVATAR_VISIBLE_LIMIT, AuthorizationState, BackendEvent, ChatAction, ChatDraft, ChatFolder,
        ChatLink, ChatList, ChatMessage, ChatPageAnchor, ChatPageQuery, ChatSummary,
        ConnectionState, DeleteScope, Document, DownloadProgress, HistoryEdge, HistoryLocation,
        HistoryWindow, LocalAttachment, MAX_PENDING_SENDS, MEDIA_VISIBLE_LIMIT, MediaFormat,
        MediaPixels, MediaPreview, MediaSource, MediaViewProgress, MediaViewSource, MessageAction,
        MessageActions, MessageAddress, MessageBody, MessagePreview, MessageReply, OutgoingMessage,
        ReactionKind, SearchPage, SearchRequest, SearchScope, SendPermissions, StickerChoice,
        StickerPack, TextStyle, VIDEO_PREVIEW_FPS, VideoControls, VideoPreviewSource,
        VideoTimeline, VideoUpdate,
    },
    tg::{Adapter, AdapterCommandError},
};

const NOTIFICATION_DELIVERY_LIMIT: usize = 4;
const MEDIA_REQUEST_LIMIT: usize = 2;
const STICKER_PREVIEW_LIMIT: usize = 32;
const VIDEO_FRAME_INTERVAL: Duration = Duration::from_millis(1000 / VIDEO_PREVIEW_FPS as u64);
const REPLY_LOOKUP_BATCH_SIZE: usize = 4;
const CHAT_PAGE_SIZE: usize = 50;
const CHAT_CACHE_LIMIT: usize = 150;
const MAX_ATTACHMENTS: usize = 8;
pub(crate) const HISTORY_CACHE_LIMIT: usize = 250;
pub(crate) const CHAT_LIST_SCROLL_ID: &str = "main-chats";
pub(crate) const CHAT_HISTORY_SCROLL_ID: &str = "chat-history";
pub(crate) const CHAT_COMPOSER_ID: &str = "chat-composer";
pub(crate) const ATTACHMENT_CAPTION_ID: &str = "attachment-caption";

/// State owned by the application's update loop.
pub(crate) struct State {
    color_scheme: crate::config::ColorScheme,
    sidebar_preferred: Option<f32>,
    sidebar_drag: Option<SidebarDrag>,
    account_menu: bool,
    reduce_motion: bool,
    emoji_picker: Option<EmojiPicker>,
    recent_emojis: Vec<&'static str>,
    ime_preedit: bool,
    composer_has_text: bool,
    text_permission_known: bool,
    backend: Adapter,
    authorization_state: Option<AuthorizationState>,
    connection_state: Option<ConnectionState>,
    phone: String,
    code: String,
    password: String,
    authorization_error: Option<String>,
    authorization_pending: Option<AuthorizationState>,
    logout_pending: bool,
    chats: Vec<ChatSummary>,
    chat_pages: ChatPages,
    chat_list: ChatList,
    folders: Vec<ChatFolder>,
    search: Option<Search>,
    link_pending: Option<(u64, watch::Sender<()>)>,
    web_link_pending: bool,
    link_error: Option<&'static str>,
    history_location: Option<HistoryLocation>,
    history_open_request: Option<u64>,
    history_highlight: Option<(MessageAddress, Instant)>,
    unread_snapshot: Option<i64>,
    jump_to_latest: bool,
    reference_timestamp: i32,
    open_chat_id: Option<i64>,
    send_permissions: SendPermissions,
    open_chat_summary: Option<ChatSummary>,
    forward_chat_summary: Option<ChatSummary>,
    window_focused: bool,
    notifications_in_flight: usize,
    closing_window: bool,
    voice_shutdown: Option<mpsc::UnboundedSender<VoiceWorkerDone>>,
    history_read: HistoryRead,
    read_in_flight: Option<PendingRead>,
    messages: Vec<ChatMessage>,
    media: VisibleMedia,
    avatars: VisibleMedia,
    video: VideoPlayback,
    media_viewer: Option<MediaViewer>,
    media_view_job: Option<PendingMediaView>,
    document_job: Option<PendingDocument>,
    document_result: Option<(MessageAddress, Result<(), &'static str>)>,
    history_pins: Vec<ChatMessage>,
    history_loading: bool,
    history_error: Option<String>,
    has_older_messages: bool,
    has_newer_messages: bool,
    history_request: Option<(u64, HistoryEdge)>,
    history_failed: Option<HistoryEdge>,
    retry_history_on_failure: bool,
    history_viewport: Option<HistoryViewport>,
    history_end_revision: u64,
    pending_sends: HashMap<i64, Option<i64>>,
    composer: text_editor::Content,
    attachments: Vec<LocalAttachment>,
    attachment_review: Option<AttachmentReview>,
    attachment_preview_request: Option<(u64, watch::Sender<()>)>,
    attachment_picker: AttachmentPicker,
    clipboard_paste: Option<u64>,
    next_temporary_message_id: i64,
    send_error: Option<String>,
    message_menu: Option<MessageMenu>,
    chat_menu: Option<ChatMenu>,
    chat_action: Option<(i64, u64)>,
    chat_action_error: Option<&'static str>,
    notification_scopes: [Option<MuteUntil>; 3],
    mute_deadline: Option<(i64, watch::Sender<()>)>,
    edit: Option<EditSession>,
    delete_confirmation: Option<DeleteConfirmation>,
    pending_mutation: Option<PendingMutation>,
    drafts: Drafts,
    sticker_picker: Option<StickerPicker>,
    voice: Option<VoiceSession>,
    peer_panel: Option<PeerPanel>,
    peer_image: VisibleMedia,
    pinned: PinnedMessages,
    sticker_media: VisibleMedia,
    reaction_menu: Option<ReactionMenu>,
    pending_reaction: Option<PendingMutation>,
    reaction_error: Option<String>,
    next_action_request_id: u64,
    message_action_error: Option<String>,
    reply_to: Option<i64>,
    reply_lookup_pending: bool,
    forward_selection: Option<ForwardSelection>,
    forward_pending: bool,
    forward_status: Option<String>,
}

#[derive(PartialEq, Eq)]
enum AttachmentPicker {
    Closed,
    Open(i64),
    DiscardResult,
}

/// Confirmation state for attachments, including a separate caption draft.
pub(crate) struct AttachmentReview {
    pub caption: text_editor::Content,
    pictures: HashMap<String, AttachmentPicture>,
    pub as_document: bool,
}

/// Decoded thumbnail and a prepared photo upload when encoding succeeded.
#[derive(Debug, Clone)]
pub(crate) struct AttachmentPicture {
    pub thumbnail: image::Handle,
    photo: Option<(LocalAttachment, (u32, u32))>,
}

/// A file dialog or selected path could not be used.
#[derive(Debug, Clone, Copy, thiserror::Error)]
pub(crate) enum AttachmentPickerError {
    #[error("Install Zenity to choose attachments.")]
    MissingProgram,
    #[error("Could not open the file picker.")]
    Unavailable,
    #[error("Only local files with UTF-8 paths can be attached.")]
    InvalidFile,
    #[error("Select at most {MAX_ATTACHMENTS} files at a time.")]
    TooManyFiles,
    #[error("The clipboard image exceeds 16 MiB.")]
    ImageTooLarge,
    #[cfg(target_os = "linux")]
    #[error("Could not read a PNG image from the clipboard.")]
    InvalidImage,
    #[cfg(target_os = "linux")]
    #[error("Could not stage the clipboard image for sending.")]
    ImageUnavailable,
    #[cfg(target_os = "linux")]
    #[error("Wait for earlier clipboard images to finish sending or remove them.")]
    TooManyImages,
}

/// Unicode groups available in the local emoji picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EmojiCategory {
    Recent,
    Smileys,
    People,
    Nature,
    Food,
    Symbols,
}

/// Search and grid state shared by both presentations of the emoji picker.
pub(crate) struct EmojiPicker {
    pub category: EmojiCategory,
    pub query: String,
    pub active: Option<usize>,
    pub opened: Instant,
}

/// Request state for the installed sticker selector.
#[derive(Default)]
pub(crate) struct StickerPicker {
    pub packs: Option<Result<Box<[StickerPack]>, &'static str>>,
    pub selected: Option<i64>,
    pub stickers: Option<Result<Box<[StickerChoice]>, &'static str>>,
    request_id: u64,
}

/// Bounded view of pinned messages in the open conversation.
#[derive(Default)]
pub(crate) struct PinnedMessages {
    pub banner: Option<crate::domain::PinnedEntry>,
    pub list_open: bool,
    pub page: Option<Result<crate::domain::PinnedPage, &'static str>>,
    pub from: i64,
    pub error: Option<String>,
    banner_request: Option<u64>,
    page_request: Option<u64>,
    mutation: Option<u64>,
}

/// Loading state for the profile opened from the conversation header.
pub(crate) struct PeerPanel {
    chat_id: i64,
    request_id: u64,
    pub data: Option<Result<crate::domain::PeerDetails, &'static str>>,
    pub members: Option<Result<crate::domain::GroupMembersPage, &'static str>>,
    pub member_offset: i32,
    members_request: Option<u64>,
}

struct VoiceSession {
    chat_id: i64,
    request_id: u64,
    phase: VoicePhase,
}

enum VoicePhase {
    Recording {
        seconds: u32,
        stop: watch::Sender<bool>,
        done: tokio::sync::oneshot::Receiver<()>,
    },
    Ready(VoiceClip),
    Preview {
        clip: VoiceClip,
        _cancel: watch::Sender<()>,
        done: tokio::sync::oneshot::Receiver<()>,
    },
    Sending {
        clip: VoiceClip,
        id: i64,
    },
}

/// Read-only composer state for the active voice note.
pub(crate) enum VoiceStatus {
    Recording { seconds: u32, stopping: bool },
    Ready(u32),
    Preview(u32),
    Sending(u32),
}

enum ComposerMedia {
    Sticker(StickerChoice),
    Voice(VoiceClip),
}

struct SidebarDrag {
    origin: f32,
    width: f32,
    preferred: Option<f32>,
    dock: bool,
}

/// Distances to the edges of the active history viewport.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HistoryViewport {
    pub chat_id: i64,
    pub offset_y: f32,
    pub remaining_y: f32,
    pub height: f32,
    pub direction: Option<HistoryScrollDirection>,
}

impl HistoryViewport {
    fn near(self, edge: HistoryEdge) -> bool {
        self.height > 0.0
            && match edge {
                HistoryEdge::Older => self.offset_y <= self.height,
                HistoryEdge::Newer => self.remaining_y <= self.height,
            }
    }
}

/// Chat and active list associated with an open sidebar context menu.
#[derive(Clone, Copy)]
pub(crate) struct ChatMenu {
    pub chat_id: i64,
    pub list: ChatList,
    pub position: Point,
    pub mute_menu: bool,
}

/// The message and window position of an open context menu.
#[derive(Clone, Copy)]
pub(crate) struct MessageMenu {
    pub message_id: i64,
    pub position: Point,
    pub actions: MessageActions,
    pub request_id: Option<u64>,
}

#[derive(Default)]
struct Drafts {
    store: Option<DraftStore>,
    account: Option<i64>,
    read_request: Option<u64>,
    local_loading: bool,
    remote: Option<Option<ChatDraft>>,
    active: Option<drafts::Record>,
    revision: u64,
    submissions: HashMap<i64, (i64, u64)>,
    recovery: bool,
    error: bool,
}

/// Available reactions tied to the message menu that requested them.
pub(crate) struct ReactionMenu {
    request_id: u64,
    pub choices: Option<Result<Box<[ReactionKind]>, String>>,
}

/// Current query, visible results, and cancellation for sidebar search.
pub(crate) struct Search {
    pub scope: SearchScope,
    pub query: String,
    pub page: Option<SearchPage>,
    pub error: Option<&'static str>,
    pending: Option<(u64, watch::Sender<()>)>,
}

impl Search {
    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }
}

#[derive(Default)]
struct ChatPages {
    removed_during_page: HashSet<i64>,
    started: bool,
    first_offset: usize,
    next_offset: usize,
    after: Option<i64>,
    finished: bool,
    pending: Option<(ChatPageQuery, ChatPageKind)>,
    viewport: Option<ChatListViewport>,
    retry: Option<ChatPageKind>,
    retry_on_failure: bool,
    refresh_required: bool,
    error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChatPageKind {
    Next,
    Previous,
    Refresh,
}

/// The first visible sidebar row and its position in the viewport.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChatListViewport {
    pub anchor: Option<i64>,
    pub inset: f32,
    pub row_height: f32,
    pub near_start: bool,
    pub near_end: bool,
}

#[derive(Clone, Copy)]
enum VisibleImageScope {
    History(i64),
    ChatAvatars,
    Stickers,
    PeerAvatar,
}

impl VisibleImageScope {
    fn cache(self, state: &mut State) -> &mut VisibleMedia {
        match self {
            Self::History(_) => &mut state.media,
            Self::ChatAvatars => &mut state.avatars,
            Self::Stickers => &mut state.sticker_media,
            Self::PeerAvatar => &mut state.peer_image,
        }
    }
}

#[derive(Default)]
struct VisibleMedia {
    generation: u64,
    wanted: Vec<MediaSource>,
    // None records an unavailable thumbnail until it leaves the viewport.
    images: HashMap<MediaSource, Option<image::Handle>>,
    pending: HashMap<u64, (u64, MediaSource)>,
}

impl VisibleMedia {
    fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.wanted.clear();
        self.images.clear();
    }
}

#[derive(Default)]
struct VideoPlayback {
    target: Option<(i64, VideoPreviewSource)>,
    pending: Option<PendingVideo>,
    frames: Vec<image::Handle>,
    frame: usize,
    next_frame: Option<Instant>,
}

/// The attachment currently being viewed or played from the chat.
pub(crate) struct MediaViewer {
    address: MessageAddress,
    pub source: MediaViewSource,
    pub status: MediaViewerStatus,
    pub video: VideoTimeline,
    frame_number: u64,
    image: Option<image::Handle>,
}

/// Display state of the media viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MediaViewerStatus {
    Waiting,
    ShowingPhoto,
    Transferring(MediaViewProgress),
    Failed(&'static str),
}

/// The state shown next to a document in history.
#[derive(Clone, Copy, Hash)]
pub(crate) enum DocumentStatus {
    Ready,
    Busy,
    Downloading(DownloadProgress),
    Cancelling,
    Saved,
    Failed(&'static str),
}

struct PendingDocument {
    address: MessageAddress,
    request_id: u64,
    progress: DownloadProgress,
    cancel: Option<watch::Sender<()>>,
}

struct PendingMediaView {
    request_id: u64,
    cancel: Option<watch::Sender<VideoControls>>,
    frames: Option<watch::Receiver<VideoUpdate>>,
}

struct PendingVideo {
    request_id: u64,
    cancel: Option<watch::Sender<()>>,
}

impl VideoPlayback {
    fn select(&mut self, target: Option<(i64, VideoPreviewSource)>) {
        self.target = target;
        if let Some(pending) = &mut self.pending {
            pending.cancel = None;
        }
        self.frames.clear();
        self.frame = 0;
        self.next_frame = None;
    }
}

#[derive(Default)]
struct HistoryRead {
    viewed_through: i64,
    accepted_through: i64,
    failed_through: i64,
}

struct PendingRead {
    request_id: u64,
    address: MessageAddress,
}

struct PendingMutation {
    request_id: u64,
    address: MessageAddress,
}

struct EditSession {
    message_id: i64,
    draft: text_editor::Content,
}

/// A message selected for deletion and the available scopes.
pub(crate) struct DeleteConfirmation {
    pub message_id: i64,
    pub actions: MessageActions,
}

/// The selected source message and optional destination of a forward.
pub(crate) struct ForwardSelection {
    pub message_id: i64,
    pub destination: Option<i64>,
}

/// Direction of a history scroll gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HistoryScrollDirection {
    Up,
    Down,
}

/// Messages handled by the application update loop.
#[derive(Debug, Clone)]
pub(crate) enum Message {
    BackendEvent(BackendEvent),
    ToggleTheme,
    ToggleAccountMenu,
    CloseAccountMenu,
    ToggleReduceMotion,
    ToggleEmoji,
    ShowEmojiTab,
    ShowStickersTab,
    SelectStickerPack(i64),
    StickersVisible {
        set_id: i64,
        start: usize,
        end: usize,
    },
    SendSticker(i32),
    StartVoiceCapture,
    FinishVoiceCapture,
    CancelVoiceCapture,
    VoiceCaptureUpdated(u64, VoiceCapture),
    PlayVoiceCapture,
    VoiceCapturePlayed(u64, Result<(), &'static str>),
    SendVoiceCapture,
    StickerRequestFailed(u64),
    CloseEmoji,
    EmojiSearchChanged(String),
    SelectEmojiCategory(EmojiCategory),
    InsertEmoji(&'static str),
    FocusEmoji {
        index: usize,
        row: usize,
    },
    FocusStep {
        backwards: bool,
    },
    ImePreedit(bool),
    ViewerSpace,
    StartSidebarDrag {
        origin: f32,
        width: f32,
        dock: bool,
    },
    MoveSidebarDivider(f32),
    FinishSidebarDrag,
    ResetSidebarWidth,
    SearchInOpenChat,
    Initialized(Result<(), AdapterCommandError>),
    PhoneChanged(String),
    CodeChanged(String),
    PasswordChanged(String),
    SubmitPhone,
    SubmitCode,
    SubmitPassword,
    AuthorizationCommandSent(AuthorizationState, Result<(), AdapterCommandError>),
    LogOut,
    LogoutCommandSent(Result<(), AdapterCommandError>),
    OpenChat(i64),
    ChatMenuRequested(i64),
    OpenChatMenu(i64, Point),
    CloseChatMenu,
    ToggleChatPin,
    ToggleChatArchive,
    OpenMuteMenu,
    SetChatMute(MuteAction),
    ChatActionUnavailable {
        chat_id: i64,
        request_id: u64,
    },
    OpenPeerPanel(i64),
    ClosePeerPanel,
    LoadGroupPage(i32),
    GroupPageFailed {
        chat_id: i64,
        request_id: u64,
    },
    PeerRequestFailed {
        chat_id: i64,
        request_id: u64,
    },
    ChatsScrolled(ChatListViewport),
    RetryChatPage,
    ChatPageQueued {
        request_id: u64,
        result: Result<(), AdapterCommandError>,
    },
    WindowFocusChanged(bool),
    NotificationDelivered,
    WindowCloseRequested(window::Id),
    HistoryReadBoundary(MessageAddress),
    ReadReceiptQueued {
        request_id: u64,
        result: Result<(), AdapterCommandError>,
    },
    ChatOpenCommandSent {
        chat_id: i64,
        request_id: u64,
        result: Result<(), AdapterCommandError>,
    },
    SelectChatList(ChatList),
    OpenSearch(SearchScope),
    SearchChanged(String),
    SubmitSearch,
    NextSearchPage,
    CloseSearch,
    SearchQueued {
        request_id: u64,
        result: Result<(), AdapterCommandError>,
    },
    OpenSearchHit {
        chat_id: i64,
        message_id: Option<i64>,
    },
    HistoryScrolled(HistoryViewport),
    JumpToLatest,
    RetryHistory,
    GoToReply(MessageAddress),
    VisibleChatAvatarsChanged(Vec<i32>),
    VisibleMediaChanged {
        chat_id: i64,
        sources: Vec<MediaSource>,
    },
    OpenMedia(MessageAddress),
    StopVoice(MessageAddress),
    OpenLink(MessageAddress, usize),
    LinkQueued {
        request_id: u64,
        result: Result<(), AdapterCommandError>,
    },
    WebLinkFinished(bool),
    DismissLinkError,
    DownloadDocument(MessageAddress),
    CancelDocument(MessageAddress),
    DocumentQueued {
        request_id: u64,
        result: Result<(), AdapterCommandError>,
    },
    CloseMedia,
    ToggleVideoPause,
    SeekVideo(u64),
    VideoViewUpdated(u64),
    MediaViewQueued {
        request_id: u64,
        result: Result<(), AdapterCommandError>,
    },
    VisibleVideoChanged {
        chat_id: i64,
        target: Option<(i64, VideoPreviewSource)>,
    },
    VideoPreviewQueued {
        request_id: u64,
        result: Result<(), AdapterCommandError>,
    },
    VideoFrameDue(Instant),
    MediaPreviewQueued {
        request_id: u64,
        result: Result<(), AdapterCommandError>,
    },
    HistoryPageQueued {
        request_id: u64,
        result: Result<(), AdapterCommandError>,
    },
    ComposerAction(text_editor::Action),
    DraftRead(u64, Result<Option<drafts::Record>, ()>),
    DraftStored(i64, u64, bool),
    DraftCommandQueued,
    DraftCleared {
        chat_id: i64,
        revision: u64,
        record: drafts::Record,
        cleared: bool,
    },
    RestoreDraft,
    OpenMessageMenu {
        chat_id: i64,
        message_id: i64,
        position: Point,
    },
    DismissMessageMenu,
    OpenReactionMenu,
    ToggleMessagePin,
    OpenPinnedPage(i64),
    ClosePinnedPage,
    JumpToPinned(i64),
    PinnedRequestFailed {
        request_id: u64,
        from: Option<i64>,
    },
    ToggleReaction(MessageAddress, ReactionKind),
    RevealSpoilers(MessageAddress),
    Escape,
    StartEdit(i64),
    CancelEdit,
    ShowDeleteConfirmation(i64),
    ConfirmDelete(DeleteScope),
    CancelDelete,
    ActionQueued {
        request_id: u64,
        result: Result<(), AdapterCommandError>,
    },
    SelectReply(i64),
    CancelReply,
    ReplyLookupQueued(Result<(), AdapterCommandError>),
    StartForward(i64),
    SelectForwardDestination(i64),
    ConfirmForward,
    CancelForward,
    ForwardQueued(Result<(), AdapterCommandError>),
    ChooseAttachments,
    AttachmentsChosen(Result<Vec<String>, AttachmentPickerError>),
    AttachmentPreviews {
        request_id: u64,
        pictures: HashMap<String, AttachmentPicture>,
    },
    AttachmentCaption(text_editor::Action),
    SendImagesAsDocuments(bool),
    CancelAttachmentReview,
    PasteIntoComposer,
    ClipboardPasteReady {
        request_id: u64,
        files: Result<Vec<LocalAttachment>, AttachmentPickerError>,
        text: Option<String>,
    },
    RemoveAttachment(usize),
    Submit,
    SendMessageCommandSent {
        chat_id: i64,
        message_ids: Vec<i64>,
        reload_history: bool,
        result: Result<(), AdapterCommandError>,
    },
}

/// Creates application state and starts the backend through an iced task.
pub(crate) fn boot(
    backend: Adapter,
    color_scheme: crate::config::ColorScheme,
) -> (State, Task<Message>) {
    let state = State {
        color_scheme,
        backend: backend.clone(),
        authorization_state: None,
        connection_state: None,
        phone: String::new(),
        code: String::new(),
        password: String::new(),
        authorization_error: None,
        authorization_pending: None,
        sidebar_preferred: None,
        sidebar_drag: None,
        account_menu: false,
        reduce_motion: false,
        emoji_picker: None,
        recent_emojis: Vec::new(),
        ime_preedit: false,
        composer_has_text: false,
        text_permission_known: false,
        logout_pending: false,
        chats: Vec::new(),
        chat_pages: ChatPages::default(),
        chat_list: ChatList::Main,
        folders: Vec::new(),
        search: None,
        link_pending: None,
        web_link_pending: false,
        link_error: None,
        history_location: None,
        history_open_request: None,
        history_highlight: None,
        unread_snapshot: None,
        jump_to_latest: false,
        reference_timestamp: current_unix_timestamp(),
        open_chat_id: None,
        send_permissions: SendPermissions::default(),
        open_chat_summary: None,
        forward_chat_summary: None,
        window_focused: false,
        notifications_in_flight: 0,
        closing_window: false,
        voice_shutdown: None,
        history_read: HistoryRead::default(),
        read_in_flight: None,
        messages: Vec::new(),
        media: VisibleMedia::default(),
        avatars: VisibleMedia::default(),
        video: VideoPlayback::default(),
        media_viewer: None,
        media_view_job: None,
        document_job: None,
        document_result: None,
        history_pins: Vec::new(),
        history_loading: false,
        history_error: None,
        has_older_messages: false,
        has_newer_messages: false,
        history_request: None,
        history_failed: None,
        retry_history_on_failure: false,
        history_viewport: None,
        history_end_revision: 0,
        pending_sends: HashMap::new(),
        attachments: Vec::new(),
        attachment_review: None,
        attachment_preview_request: None,
        attachment_picker: AttachmentPicker::Closed,
        clipboard_paste: None,
        composer: text_editor::Content::new(),
        next_temporary_message_id: -1,
        send_error: None,
        message_menu: None,
        chat_menu: None,
        chat_action: None,
        chat_action_error: None,
        notification_scopes: [None; 3],
        mute_deadline: None,
        edit: None,
        delete_confirmation: None,
        pending_mutation: None,
        drafts: Drafts::default(),
        sticker_picker: None,
        voice: None,
        peer_panel: None,
        peer_image: VisibleMedia::default(),
        pinned: PinnedMessages::default(),
        sticker_media: VisibleMedia::default(),
        reaction_menu: None,
        pending_reaction: None,
        reaction_error: None,
        next_action_request_id: 0,
        message_action_error: None,
        reply_to: None,
        reply_lookup_pending: false,
        forward_selection: None,
        forward_pending: false,
        forward_status: None,
    };
    let task = Task::perform(
        async move { backend.initialize().await },
        Message::Initialized,
    );
    (state, task)
}

/// Subscribes the application to backend events.
pub(crate) fn subscription(state: &State) -> Subscription<Message> {
    let events = Subscription::batch([
        state.backend.subscription().map(Message::BackendEvent),
        event::listen_with(window_focus_event),
        event::listen_with(workspace_shortcut),
    ]);
    if state.message_menu.is_some()
        || state.edit.is_some()
        || state.delete_confirmation.is_some()
        || state.media_viewer.is_some()
    {
        Subscription::batch([events, event::listen_with(message_menu_event)])
    } else {
        events
    }
}

fn window_focus_event(event: Event, _: event::Status, id: window::Id) -> Option<Message> {
    match event {
        Event::Window(window::Event::Focused) => Some(Message::WindowFocusChanged(true)),
        Event::Window(window::Event::Unfocused) => Some(Message::WindowFocusChanged(false)),
        Event::Window(window::Event::CloseRequested) => Some(Message::WindowCloseRequested(id)),
        Event::Window(window::Event::Resized(_)) => {
            tracing::debug!(target: "tg_desktop_rs::perf", event = "resize_seen");
            None
        }
        _ => None,
    }
}

fn workspace_shortcut(event: Event, status: event::Status, _: window::Id) -> Option<Message> {
    match event {
        Event::InputMethod(iced::advanced::input_method::Event::Preedit(value, _)) => {
            Some(Message::ImePreedit(!value.is_empty()))
        }
        Event::InputMethod(iced::advanced::input_method::Event::Closed) => {
            Some(Message::ImePreedit(false))
        }
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(Named::Tab),
            modifiers,
            ..
        }) if status == event::Status::Ignored
            && !modifiers.control()
            && !modifiers.alt()
            && !modifiers.logo() =>
        {
            Some(Message::FocusStep {
                backwards: modifiers.shift(),
            })
        }
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(Named::Space),
            repeat: false,
            ..
        }) if status == event::Status::Ignored => Some(Message::ViewerSpace),
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(Named::Escape),
            ..
        }) => Some(Message::Escape),
        Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modifiers,
            repeat: false,
            ..
        }) if modifiers.control() && !modifiers.alt() && !modifiers.logo() => match key.as_ref() {
            keyboard::Key::Character("k" | "K") => Some(Message::OpenSearch(SearchScope::Global)),
            keyboard::Key::Character("f" | "F") => Some(Message::SearchInOpenChat),
            _ => None,
        },
        _ => None,
    }
}

fn message_menu_event(event: Event, status: event::Status, _: window::Id) -> Option<Message> {
    match event {
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))
            if status == event::Status::Ignored =>
        {
            Some(Message::DismissMessageMenu)
        }
        Event::Mouse(mouse::Event::WheelScrolled { .. }) if status == event::Status::Ignored => {
            Some(Message::DismissMessageMenu)
        }
        Event::Window(window::Event::Resized(_)) => Some(Message::DismissMessageMenu),
        _ => None,
    }
}

pub(crate) fn boot_with_drafts(
    backend: Adapter,
    scheme: crate::config::ColorScheme,
    store: DraftStore,
    voice_shutdown: mpsc::UnboundedSender<VoiceWorkerDone>,
) -> (State, Task<Message>) {
    let (mut state, task) = boot(backend, scheme);
    state.drafts.store = Some(store);
    state.voice_shutdown = Some(voice_shutdown);
    (state, task)
}

/// Signals that the active voice worker has stopped using its resources.
pub(crate) type VoiceWorkerDone = oneshot::Receiver<()>;

/// Finishes shutdown after the window has closed.
pub(crate) async fn finish_shutdown(
    backend: &Adapter,
    drafts: &DraftStore,
    voice_worker: Option<VoiceWorkerDone>,
) -> Result<(), AdapterCommandError> {
    let flush = drafts.flush();
    if let Some(voice_worker) = voice_worker {
        let _ = voice_worker.await;
    }
    let _ = flush.await;
    backend.shutdown().await
}

/// Applies backend events and command results to application state.
pub(crate) fn update(state: &mut State, message: Message) -> Task<Message> {
    if state.closing_window {
        return Task::none();
    }
    match message {
        Message::WindowCloseRequested(id) => {
            state.closing_window = true;
            close_media_view(state);
            if let Some(voice_worker) = cancel_voice(state)
                && let Some(shutdown) = state.voice_shutdown.take()
            {
                let _ = shutdown.send(voice_worker);
            }
            return window::close(id);
        }
        Message::ToggleAccountMenu => {
            state.account_menu = !state.account_menu;
            state.message_menu = None;
            state.emoji_picker = None;
            if !state.account_menu {
                return focus_conversation(state);
            }
        }
        Message::CloseAccountMenu => {
            state.account_menu = false;
            return focus_conversation(state);
        }
        Message::ToggleReduceMotion => state.reduce_motion = !state.reduce_motion,
        Message::StartSidebarDrag {
            origin,
            width,
            dock,
        } => {
            state.sidebar_drag = Some(SidebarDrag {
                origin,
                width,
                preferred: state.sidebar_preferred,
                dock,
            });
        }
        Message::MoveSidebarDivider(position) => {
            if let Some(drag) = &state.sidebar_drag {
                state.sidebar_preferred = Some(drag.width + position - drag.origin);
            }
        }
        Message::FinishSidebarDrag => state.sidebar_drag = None,
        Message::ResetSidebarWidth => {
            state.sidebar_preferred = None;
            state.sidebar_drag = None;
        }
        Message::SearchInOpenChat => {
            if state.attachment_review.is_none()
                && let Some(id) = state.open_chat_id
            {
                return update(state, Message::OpenSearch(SearchScope::Chat(id)));
            }
        }
        Message::FocusStep { backwards } => {
            return if backwards {
                iced::widget::operation::focus_previous()
            } else {
                iced::widget::operation::focus_next()
            };
        }
        Message::ImePreedit(active) => state.ime_preedit = active,
        Message::ViewerSpace => {
            if state
                .media_viewer
                .as_ref()
                .is_some_and(|viewer| matches!(viewer.source, MediaViewSource::Video { .. }))
            {
                return update(state, Message::ToggleVideoPause);
            }
        }
        Message::ToggleEmoji => {
            if state.emoji_picker.is_some() {
                return update(state, Message::CloseEmoji);
            }
            if state.emoji_available() {
                state.sticker_picker = None;
                state.sticker_media.reset();
                state.message_menu = None;
                state.account_menu = false;
                state.emoji_picker = Some(EmojiPicker {
                    category: if state.recent_emojis.is_empty() {
                        EmojiCategory::Smileys
                    } else {
                        EmojiCategory::Recent
                    },
                    query: String::new(),
                    active: None,
                    opened: Instant::now(),
                });
                return iced::widget::operation::focus("emoji-search");
            }
        }
        Message::CloseEmoji => {
            state.sticker_picker = None;
            state.sticker_media.reset();
            state.emoji_picker = None;
            return focus_conversation(state);
        }
        Message::ShowEmojiTab => {
            state.sticker_picker = None;
            state.sticker_media.reset();
            return iced::widget::operation::focus("emoji-search");
        }
        Message::ShowStickersTab
        | Message::BackendEvent(BackendEvent::InstalledStickersChanged) => {
            let recovering = matches!(message, Message::ShowStickersTab);
            if state.emoji_picker.is_some()
                && state.can_send_stickers()
                && (recovering || state.sticker_picker.is_some())
            {
                let request_id = state.action_request_id();
                state.sticker_media.reset();
                state.sticker_picker = Some(StickerPicker {
                    request_id,
                    ..StickerPicker::default()
                });
                let backend = state.backend.clone();
                return Task::perform(
                    async move { backend.load_sticker_packs(request_id).await },
                    move |result| {
                        if result.is_err() {
                            Message::StickerRequestFailed(request_id)
                        } else {
                            Message::DraftCommandQueued
                        }
                    },
                );
            }
        }
        Message::BackendEvent(BackendEvent::StickerPacks { request_id, result }) => {
            if let Some(picker) = &mut state.sticker_picker
                && picker.request_id == request_id
            {
                let first = result
                    .as_ref()
                    .ok()
                    .and_then(|packs| packs.first())
                    .map(|pack| pack.id);
                picker.packs = Some(result);
                if let Some(first) = first {
                    return update(state, Message::SelectStickerPack(first));
                }
            }
        }
        Message::SelectStickerPack(set_id) => {
            let request_id = state.action_request_id();
            if let Some(picker) = &mut state.sticker_picker
                && picker.packs.as_ref().is_some_and(|result| {
                    result
                        .as_ref()
                        .is_ok_and(|packs| packs.iter().any(|pack| pack.id == set_id))
                })
            {
                picker.request_id = request_id;
                picker.selected = Some(set_id);
                picker.stickers = None;
                state.sticker_media.reset();
                let backend = state.backend.clone();
                return Task::batch([
                    iced::widget::operation::snap_to(
                        "sticker-grid",
                        iced::widget::scrollable::RelativeOffset::START,
                    ),
                    Task::perform(
                        async move { backend.load_sticker_pack(set_id, request_id).await },
                        move |result| {
                            if result.is_err() {
                                Message::StickerRequestFailed(request_id)
                            } else {
                                Message::DraftCommandQueued
                            }
                        },
                    ),
                ]);
            }
        }
        Message::BackendEvent(BackendEvent::StickerPackLoaded { request_id, result }) => {
            if let Some(picker) = &mut state.sticker_picker
                && picker.request_id == request_id
            {
                picker.stickers = Some(result);
                if let Some(set_id) = picker.selected {
                    return update(
                        state,
                        Message::StickersVisible {
                            set_id,
                            start: 0,
                            end: 20,
                        },
                    );
                }
            }
        }
        Message::StickerRequestFailed(request_id) => {
            if let Some(picker) = &mut state.sticker_picker
                && picker.request_id == request_id
            {
                if picker.selected.is_some() {
                    picker.stickers = Some(Err("Couldn't load this sticker pack."));
                } else {
                    picker.packs = Some(Err("Couldn't load installed sticker packs."));
                }
            }
        }
        Message::StickersVisible { set_id, start, end } => {
            if let Some(stickers) = state
                .sticker_picker
                .as_ref()
                .filter(|picker| picker.selected == Some(set_id))
                .and_then(|picker| picker.stickers.as_ref())
                .and_then(|result| result.as_ref().ok())
            {
                let cache = &mut state.sticker_media;
                cache.wanted = stickers
                    .iter()
                    .take(end)
                    .skip(start)
                    .filter_map(|sticker| sticker.preview.clone())
                    .take(STICKER_PREVIEW_LIMIT)
                    .collect();
                cache
                    .images
                    .retain(|source, _| cache.wanted.contains(source));
                return request_visible_images(state, VisibleImageScope::Stickers);
            }
        }
        Message::SendSticker(file_id) => {
            if state.can_send_stickers()
                && let Some(chat_id) = state.open_chat_id
                && let Some(sticker) = state
                    .sticker_picker
                    .as_ref()
                    .and_then(|picker| picker.stickers.as_ref())
                    .and_then(|result| result.as_ref().ok())
                    .and_then(|stickers| stickers.iter().find(|sticker| sticker.file_id == file_id))
                    .cloned()
            {
                if state.pending_sends.len() >= MAX_PENDING_SENDS {
                    state.send_error = Some("Wait for earlier messages to finish sending.".into());
                    return Task::none();
                }
                state.sticker_picker = None;
                state.sticker_media.reset();
                state.emoji_picker = None;
                return send_composer_media(state, chat_id, ComposerMedia::Sticker(sticker));
            }
        }
        Message::StartVoiceCapture => {
            if let Some(chat_id) = state.open_chat_id
                && state.can_record_voice()
            {
                state.send_error = None;
                let request_id = state.action_request_id();
                let (stop, control) = watch::channel(false);
                let (finished, done) = tokio::sync::oneshot::channel();
                state.voice = Some(VoiceSession {
                    chat_id,
                    request_id,
                    phase: VoicePhase::Recording {
                        seconds: 0,
                        stop,
                        done,
                    },
                });
                return Task::run(Adapter::record_voice(control, finished), move |event| {
                    Message::VoiceCaptureUpdated(request_id, event)
                });
            }
        }
        Message::FinishVoiceCapture => {
            if let Some(VoiceSession {
                phase: VoicePhase::Recording { stop, .. },
                ..
            }) = &state.voice
            {
                stop.send_replace(true);
            }
        }
        Message::CancelVoiceCapture => {
            drop(cancel_voice(state));
        }
        Message::VoiceCaptureUpdated(request_id, event) => {
            if let Some(session) = &mut state.voice
                && session.request_id == request_id
                && let VoicePhase::Recording { seconds, .. } = &mut session.phase
            {
                match event {
                    VoiceCapture::Elapsed(elapsed) => *seconds = elapsed,
                    VoiceCapture::Finished(Ok(clip)) => session.phase = VoicePhase::Ready(clip),
                    VoiceCapture::Finished(Err(error)) => {
                        state.voice = None;
                        state.send_error = Some(error.into());
                    }
                }
            }
        }
        Message::PlayVoiceCapture => {
            let request_id = state.action_request_id();
            if let Some(session) = &mut state.voice
                && let VoicePhase::Ready(clip) = &session.phase
            {
                let clip = clip.clone();
                let playback = clip.clone();
                let (cancel, receiver) = watch::channel(());
                let (finished, done) = tokio::sync::oneshot::channel();
                session.request_id = request_id;
                session.phase = VoicePhase::Preview {
                    clip,
                    _cancel: cancel,
                    done,
                };
                return Task::perform(
                    async move { Adapter::preview_voice(playback, receiver, finished).await },
                    move |result| Message::VoiceCapturePlayed(request_id, result),
                );
            } else if let Some(session) = &mut state.voice
                && let VoicePhase::Preview { clip, .. } = &session.phase
            {
                session.phase = VoicePhase::Ready(clip.clone());
            }
        }
        Message::VoiceCapturePlayed(request_id, result) => {
            if let Some(session) = &mut state.voice
                && session.request_id == request_id
                && let VoicePhase::Preview { clip, .. } = &session.phase
            {
                session.phase = VoicePhase::Ready(clip.clone());
                state.send_error = result.err().map(str::to_owned);
            }
        }
        Message::SendVoiceCapture => {
            if state.send_permissions.voice
                && let Some(session) = &mut state.voice
                && state.open_chat_id == Some(session.chat_id)
                && let VoicePhase::Ready(clip) = &session.phase
            {
                if state.pending_sends.len() >= MAX_PENDING_SENDS {
                    state.send_error = Some("Wait for earlier messages to finish sending.".into());
                    return Task::none();
                }
                let (chat_id, clip) = (session.chat_id, clip.clone());
                session.phase = VoicePhase::Sending {
                    clip: clip.clone(),
                    id: state.next_temporary_message_id,
                };
                return send_composer_media(state, chat_id, ComposerMedia::Voice(clip));
            }
        }
        Message::EmojiSearchChanged(query) => {
            if let Some(picker) = &mut state.emoji_picker {
                picker.query = query.chars().take(64).collect();
                picker.active = None;
                return iced::widget::operation::snap_to(
                    "emoji-grid",
                    iced::widget::scrollable::RelativeOffset::START,
                );
            }
        }
        Message::SelectEmojiCategory(category) => {
            if let Some(picker) = &mut state.emoji_picker {
                picker.category = category;
                picker.query.clear();
                picker.active = None;
                return iced::widget::operation::snap_to(
                    "emoji-grid",
                    iced::widget::scrollable::RelativeOffset::START,
                );
            }
        }
        Message::InsertEmoji(glyph) => {
            if state.emoji_picker.is_some() && state.emoji_available() {
                state
                    .composer
                    .perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                        std::sync::Arc::new(glyph.to_owned()),
                    )));
                state.refresh_composer_has_text();
                state.recent_emojis.retain(|recent| *recent != glyph);
                state.recent_emojis.insert(0, glyph);
                state.recent_emojis.truncate(24);
                state.send_error = None;
                return save_composer_draft(state);
            }
        }
        Message::FocusEmoji { index, row } => {
            if let Some(picker) = &mut state.emoji_picker {
                picker.active = Some(index);
                return iced::widget::operation::focus(format!("emoji-{index}")).chain(
                    iced::widget::operation::scroll_to(
                        "emoji-grid",
                        iced::widget::operation::AbsoluteOffset {
                            x: 0.0,
                            y: row.saturating_sub(2) as f32 * 35.0,
                        },
                    ),
                );
            }
        }
        Message::ToggleTheme => {
            use crate::config::ColorScheme;
            state.color_scheme = match state.color_scheme {
                ColorScheme::Light => ColorScheme::Dark,
                ColorScheme::Dark => ColorScheme::Light,
            };
        }
        Message::BackendEvent(BackendEvent::AuthorizationChanged(authorization_state)) => {
            if state.authorization_state != Some(authorization_state) {
                state.authorization_pending = None;
            }
            if authorization_state == AuthorizationState::Closed {
                state.authorization_state = None;
                state.connection_state = None;
                state.authorization_error = None;
                state.logout_pending = false;
                state.chats.clear();
                state.avatars.reset();
                state.chat_pages = ChatPages::default();
                state.chat_list = ChatList::Main;
                state.folders.clear();
                state.search = None;
                state.emoji_picker = None;
                state.recent_emojis.clear();
                state.account_menu = false;
                state.ime_preedit = false;
                state.composer_has_text = false;
                state.link_pending = None;
                state.link_error = None;
                state.history_location = None;
                state.open_chat_id = None;
                state.open_chat_summary = None;
                state.history_read = HistoryRead::default();
                state.read_in_flight = None;
                state.message_menu = None;
                state.edit = None;
                state.delete_confirmation = None;
                state.peer_panel = None;
                state.peer_image.reset();
                drop(cancel_voice(state));
                state.pinned = PinnedMessages::default();
                state.chat_menu = None;
                state.chat_action = None;
                state.chat_action_error = None;
                state.notification_scopes = [None; 3];
                state.mute_deadline = None;
                state.pending_mutation = None;
                let store = state.drafts.store.take();
                state.drafts = Drafts {
                    store,
                    ..Drafts::default()
                };
                state.reaction_menu = None;
                state.pending_reaction = None;
                state.reaction_error = None;
                state.message_action_error = None;
                state.messages.clear();
                state.document_result = None;
                if let Some(job) = &mut state.document_job {
                    job.cancel = None;
                }
                state.media.reset();
                state.video.select(None);
                close_media_view(state);
                state.history_pins.clear();
                state.pending_sends.clear();
                clear_attachments(state);
                state.has_older_messages = false;
                state.has_newer_messages = false;
                state.history_request = None;
                state.history_failed = None;
                state.retry_history_on_failure = false;
                state.history_viewport = None;
                state.composer = text_editor::Content::new();
                state.send_error = None;
                state.reply_to = None;
                state.forward_selection = None;
                state.forward_chat_summary = None;
                state.forward_pending = false;
                state.forward_status = None;
                let backend = state.backend.clone();
                return Task::perform(
                    async move { backend.initialize().await },
                    Message::Initialized,
                );
            }
            if authorization_state == AuthorizationState::Ready
                && state.authorization_state != Some(AuthorizationState::Ready)
            {
                tracing::debug!(target: "tg_desktop_rs::perf", event = "auth_ready");
            }
            state.authorization_state = Some(authorization_state);
            state.authorization_error = None;
            if authorization_state != AuthorizationState::WaitPhoneNumber {
                state.phone.clear();
            }
            if authorization_state != AuthorizationState::WaitCode {
                state.code.clear();
            }
            if authorization_state != AuthorizationState::WaitPassword {
                state.password.clear();
            }
            tracing::info!(
                state = authorization_state.as_str(),
                "Telegram authorization state changed"
            );
            if authorization_state == AuthorizationState::Ready && !state.chat_pages.started {
                return request_next_chat_page(state);
            }
        }
        Message::BackendEvent(BackendEvent::ConnectionChanged(connection)) => {
            let reconnecting = state.connection_state.is_some_and(|previous| {
                previous != ConnectionState::Online && connection == ConnectionState::Online
            });
            state.connection_state = Some(connection);
            if connection != ConnectionState::Online {
                state.chat_pages.retry_on_failure = false;
                state.retry_history_on_failure = false;
            }
            if reconnecting
                && state.authorization_state == Some(AuthorizationState::Ready)
                && !state.logout_pending
            {
                state.chat_pages.retry_on_failure = state.chat_pages.pending.is_some();
                state.retry_history_on_failure =
                    state.history_loading || state.history_request.is_some();
                let dialog_task = if state.chat_pages.error.is_some() {
                    retry_chat_page(state)
                } else {
                    Task::none()
                };
                let draft_task = sync_active_draft(state);
                return Task::batch([dialog_task, retry_open_history(state), draft_task]);
            }
        }
        Message::BackendEvent(BackendEvent::AuthorizationError(error)) => {
            state.authorization_pending = None;
            state.authorization_error = Some(error);
            state.password.clear();
            state.logout_pending = false;
        }
        Message::BackendEvent(BackendEvent::ChatSendPermissions {
            chat_id,
            permissions,
        }) => {
            if state.open_chat_id == Some(chat_id) {
                state.send_permissions = permissions;
                if let Some(review) = &mut state.attachment_review {
                    match (permissions.photos, permissions.documents) {
                        (true, false) => review.as_document = false,
                        (false, true) => review.as_document = true,
                        _ => {}
                    }
                }
                state.text_permission_known = true;
                if !state.composer_visible() {
                    state.emoji_picker = None;
                }
                if !permissions.documents
                    && !permissions.photos
                    && state.attachment_picker == AttachmentPicker::Open(chat_id)
                {
                    state.attachment_picker = AttachmentPicker::DiscardResult;
                }
            }
        }
        Message::BackendEvent(BackendEvent::ChatFoldersUpdated(folders)) => {
            state.folders = folders;
            if matches!(state.chat_list, ChatList::Folder(_))
                && !state
                    .folders
                    .iter()
                    .any(|folder| folder.list == state.chat_list)
            {
                return switch_chat_list(state, ChatList::Main);
            }
        }
        Message::SelectChatList(list) => {
            if matches!(list, ChatList::Main | ChatList::Archive)
                || state.folders.iter().any(|folder| folder.list == list)
            {
                return switch_chat_list(state, list);
            }
        }
        Message::BackendEvent(BackendEvent::ChatUpdated(list, chat)) if state.chat_list == list => {
            state.chat_pages.removed_during_page.remove(&chat.id);
            update_pinned_chat(state, &chat);
            if let Some(existing) = state
                .chats
                .iter_mut()
                .find(|existing| existing.id == chat.id)
            {
                update_chat_summary(existing, chat);
                sort_chats(&mut state.chats);
            } else if state.chat_pages.started {
                add_live_chat(state, chat);
            }
            return update_mute_deadline(state);
        }
        Message::BackendEvent(BackendEvent::ChatAvatarChanged { chat_id, file_id }) => {
            for chat in state.chat_entries_mut(chat_id) {
                chat.avatar_file_id = file_id;
            }
        }
        Message::BackendEvent(BackendEvent::ChatPageLoaded {
            request_id,
            offset,
            next_offset,
            next_after,
            has_more,
            mut chats,
        }) => {
            if let Some((_, kind)) = state
                .chat_pages
                .pending
                .filter(|(query, _)| query.request_id == request_id)
            {
                state.chat_pages.pending = None;
                let removed = std::mem::take(&mut state.chat_pages.removed_during_page);
                if !removed.is_empty() {
                    chats.retain(|chat| !removed.contains(&chat.id));
                    state.chat_pages.refresh_required = true;
                }
                state.chat_pages.retry_on_failure = false;
                state.chat_pages.error = None;
                state.chat_pages.retry = None;
                let viewport = state.chat_pages.viewport;
                if state.chats.len() + chats.len() > CHAT_CACHE_LIMIT
                    && viewport.is_some_and(|viewport| match kind {
                        ChatPageKind::Next => !viewport.near_end,
                        ChatPageKind::Previous => !viewport.near_start,
                        ChatPageKind::Refresh => false,
                    })
                {
                    return refresh_pending_chat_pages(state);
                }
                match kind {
                    ChatPageKind::Next => {
                        if state.chats.is_empty() {
                            state.chat_pages.first_offset = offset;
                        }
                        state.chat_pages.next_offset = next_offset;
                        state.chat_pages.after = next_after;
                        state.chat_pages.finished = !has_more;
                    }
                    ChatPageKind::Previous => {
                        state.chat_pages.first_offset = offset;
                    }
                    ChatPageKind::Refresh => {
                        state.chat_pages.first_offset = offset;
                        state.chat_pages.next_offset = next_offset;
                        state.chat_pages.after = next_after;
                        state.chat_pages.finished &= !has_more;
                        state
                            .chats
                            .retain(|chat| chats.iter().any(|loaded| loaded.id == chat.id));
                    }
                }
                if state.chats.is_empty() && !chats.is_empty() {
                    tracing::debug!(target: "tg_desktop_rs::perf", event = "dialogs_ready");
                }
                for chat in chats {
                    if let Some(existing) = state
                        .chats
                        .iter_mut()
                        .find(|existing| existing.id == chat.id)
                    {
                        // Keep the live summary when an adjacent page overlaps.
                        if kind == ChatPageKind::Refresh {
                            update_chat_summary(existing, chat);
                        }
                    } else {
                        state.chats.push(chat);
                    }
                }
                if kind == ChatPageKind::Refresh {
                    for chat in [
                        &mut state.open_chat_summary,
                        &mut state.forward_chat_summary,
                    ]
                    .into_iter()
                    .flatten()
                    {
                        if let Some(updated) = state.chats.iter().find(|entry| entry.id == chat.id)
                        {
                            update_chat_summary(chat, updated.clone());
                        }
                    }
                }
                sort_chats(&mut state.chats);
                trim_chats(state, kind);
                let follow_up = if state.chat_pages.refresh_required {
                    refresh_chat_pages(state)
                } else if state.chats.len() < CHAT_PAGE_SIZE
                    && has_more
                    && kind == ChatPageKind::Next
                {
                    request_next_chat_page(state)
                } else {
                    Task::none()
                };
                return Task::batch([
                    restore_chat_scroll(state, viewport),
                    follow_up,
                    update_mute_deadline(state),
                ]);
            }
        }
        Message::BackendEvent(BackendEvent::ChatPageFailed {
            request_id,
            message,
        }) => {
            return fail_chat_page(state, request_id, message);
        }
        Message::BackendEvent(BackendEvent::ChatListInvalidated) => {
            state.chat_pages.refresh_required = true;
            return refresh_chat_pages(state);
        }
        Message::BackendEvent(BackendEvent::ChatMuteChanged { chat_id, mute }) => {
            for chat in state.chat_entries_mut(chat_id) {
                chat.notifications.mute = mute;
            }
            return update_mute_deadline(state);
        }
        Message::BackendEvent(BackendEvent::ScopeMuteChanged(scope, mute)) => {
            state.notification_scopes[scope.index()] = Some(mute);
            return update_mute_deadline(state);
        }
        Message::BackendEvent(BackendEvent::MuteDeadlineReached(deadline)) => {
            if state
                .mute_deadline
                .as_ref()
                .is_some_and(|(expected, _)| *expected == deadline)
            {
                state.mute_deadline = None;
                return update_mute_deadline(state);
            }
        }
        Message::BackendEvent(BackendEvent::NotificationCandidate {
            address,
            title,
            muted,
            last_read_message_id,
        }) => {
            // A candidate may have been checked before the latest settings event.
            let muted = muted
                || state
                    .chat(address.chat_id)
                    .is_some_and(|chat| state.chat_is_muted(chat));
            let read_boundary = state
                .chat(address.chat_id)
                .map_or(last_read_message_id, |chat| {
                    last_read_message_id.max(chat.last_read_inbox_message_id)
                });
            if cfg!(target_os = "linux")
                && state.authorization_state == Some(AuthorizationState::Ready)
                && !state.logout_pending
                && state.notifications_in_flight < NOTIFICATION_DELIVERY_LIMIT
                && should_notify(
                    true,
                    muted,
                    address,
                    read_boundary,
                    state.window_focused,
                    state.open_chat_id,
                )
            {
                state.notifications_in_flight += 1;
                return Task::perform(deliver_notification(title), |()| {
                    Message::NotificationDelivered
                });
            }
        }
        Message::NotificationDelivered => {
            state.notifications_in_flight = state.notifications_in_flight.saturating_sub(1);
        }
        Message::BackendEvent(BackendEvent::ChatInboxRead {
            chat_id,
            last_read_message_id,
            unread_count,
        }) => {
            for chat in state.chat_entries_mut(chat_id) {
                if last_read_message_id >= chat.last_read_inbox_message_id {
                    chat.last_read_inbox_message_id = last_read_message_id;
                    chat.unread_count = unread_count;
                }
            }
        }
        Message::BackendEvent(BackendEvent::ChatOutboxRead {
            chat_id,
            last_read_message_id,
        }) => {
            for chat in state.chat_entries_mut(chat_id) {
                if let Some(read) = &mut chat.last_read_outbox_message_id {
                    *read = (*read).max(last_read_message_id);
                }
            }
        }
        Message::BackendEvent(BackendEvent::ReadReceiptFinished {
            request_id,
            accepted,
        }) => {
            return finish_read_receipt(state, request_id, accepted);
        }
        Message::BackendEvent(BackendEvent::ChatRemoved(list, chat_id))
            if state.chat_list == list =>
        {
            if state.chat_pages.pending.is_some()
                && state.chat_pages.removed_during_page.len() < CHAT_CACHE_LIMIT
            {
                state.chat_pages.removed_during_page.insert(chat_id);
            }
            if state.chat_menu.is_some_and(|menu| menu.chat_id == chat_id) {
                state.chat_menu = None;
            }
            let before = state.chats.len();
            state.chats.retain(|chat| chat.id != chat_id);
            if state.chats.len() < before
                && state.chat_pages.next_offset > state.chat_pages.first_offset
            {
                state.chat_pages.next_offset -= 1;
            }
            if state
                .forward_chat_summary
                .as_ref()
                .is_some_and(|chat| chat.id == chat_id)
            {
                state.forward_chat_summary = None;
                if let Some(selection) = &mut state.forward_selection {
                    selection.destination = None;
                }
            }
        }
        Message::BackendEvent(BackendEvent::ChatUpdated(..) | BackendEvent::ChatRemoved(..)) => {}
        Message::BackendEvent(BackendEvent::AccountIdentified(account)) => {
            if state.drafts.account != Some(account) {
                state.drafts.account = Some(account);
                if let (Some(chat_id), Some(record), Some(store)) = (
                    state.open_chat_id,
                    &state.drafts.active,
                    &state.drafts.store,
                ) {
                    let revision = record.revision;
                    let write = store.write((account, chat_id), record.clone());
                    return Task::perform(
                        async move { write.await.is_ok_and(|result| result.is_ok()) },
                        move |saved| Message::DraftStored(chat_id, revision, saved),
                    );
                }
                return begin_draft_read(state);
            }
        }
        Message::BackendEvent(BackendEvent::ChatDraft {
            chat_id,
            request,
            draft,
        }) => {
            if state.open_chat_id == Some(chat_id)
                && (request.is_none() || request == state.drafts.read_request)
            {
                state.drafts.remote = Some(draft);
                apply_remote_draft(state);
            }
        }
        Message::BackendEvent(BackendEvent::DraftSynced {
            chat_id,
            revision,
            accepted,
        }) => {
            if accepted
                && state.open_chat_id == Some(chat_id)
                && let Some(active) = state.drafts.active.as_mut()
                && active.revision == revision
                && active.dirty
            {
                active.dirty = false;
                if let Some(key) = draft_key(state, chat_id)
                    && let (Some(store), Some(active)) = (&state.drafts.store, &state.drafts.active)
                {
                    drop(store.replace(key, revision, active.clone()));
                }
            }
        }
        Message::DraftRead(request, result) => {
            if state.drafts.read_request == Some(request) {
                state.drafts.local_loading = false;
                match result {
                    Ok(record) => {
                        if state.drafts.active.is_none() {
                            if let Some(record) = record {
                                state.drafts.revision = state.drafts.revision.max(record.revision);
                                set_draft_text(state, &record.text);
                                state.drafts.active = Some(record);
                            }
                            apply_remote_draft(state);
                            return sync_active_draft(state);
                        }
                    }
                    Err(()) => state.drafts.error = true,
                }
            }
        }
        Message::DraftCommandQueued => {}
        Message::DraftStored(chat_id, revision, saved) => {
            if state.open_chat_id == Some(chat_id)
                && state
                    .drafts
                    .active
                    .as_ref()
                    .is_some_and(|active| active.revision == revision)
            {
                state.drafts.error = !saved;
                return sync_active_draft(state);
            }
        }
        Message::DraftCleared {
            chat_id,
            revision,
            record,
            cleared,
        } => {
            if cleared {
                if state.open_chat_id == Some(chat_id)
                    && state
                        .drafts
                        .active
                        .as_ref()
                        .is_some_and(|active| active.revision == revision)
                {
                    state.drafts.active = Some(record.clone());
                    state.drafts.recovery = false;
                }
                return sync_draft(state, chat_id, record);
            }
        }
        Message::RestoreDraft => {
            if state.drafts.recovery
                && state.edit.is_none()
                && state.composer.text().is_empty()
                && let Some(record) = state.drafts.active.as_ref()
            {
                let text = record.text.clone();
                set_draft_text(state, &text);
                state.drafts.recovery = false;
                return focus_conversation(state);
            }
        }
        Message::ChatMenuRequested(_) => {}
        Message::OpenChatMenu(chat_id, position) => {
            if state.chats.iter().any(|chat| chat.id == chat_id)
                && state.forward_selection.is_none()
            {
                state.message_menu = None;
                state.account_menu = false;
                state.chat_action_error = None;
                state.chat_menu = Some(ChatMenu {
                    chat_id,
                    list: state.chat_list,
                    position,
                    mute_menu: false,
                });
            }
        }
        Message::CloseChatMenu => state.chat_menu = None,
        Message::ToggleChatPin => {
            if let Some(menu) = state.chat_menu
                && let Some(chat) = state.chats.iter().find(|chat| chat.id == menu.chat_id)
            {
                return start_chat_action(
                    state,
                    menu,
                    ChatAction::Pin {
                        list: menu.list,
                        pinned: !chat.is_pinned,
                    },
                );
            }
        }
        Message::OpenMuteMenu => {
            if let Some(menu) = &mut state.chat_menu {
                menu.mute_menu = true;
            }
        }
        Message::SetChatMute(action) => {
            if let Some(menu) = state.chat_menu
                && state
                    .chats
                    .iter()
                    .any(|chat| chat.id == menu.chat_id && !chat.is_saved_messages)
            {
                return start_chat_action(state, menu, ChatAction::Mute(action));
            }
        }
        Message::ToggleChatArchive => {
            if let Some(menu) = state.chat_menu
                && let Some(chat) = state.chats.iter().find(|chat| chat.id == menu.chat_id)
                && (!chat.is_saved_messages || chat.is_archived)
            {
                let target = if chat.is_archived {
                    ChatList::Main
                } else {
                    ChatList::Archive
                };
                return start_chat_action(state, menu, ChatAction::MoveTo(target));
            }
        }
        Message::ChatActionUnavailable {
            chat_id,
            request_id,
        } => {
            return update(
                state,
                Message::BackendEvent(BackendEvent::ChatActionFinished {
                    chat_id,
                    request_id,
                    result: Err("Telegram is unavailable."),
                }),
            );
        }
        Message::BackendEvent(BackendEvent::ChatActionFinished {
            chat_id,
            request_id,
            result,
        }) => {
            if state.chat_action == Some((chat_id, request_id)) {
                state.chat_action = None;
                state.chat_action_error = result.err();
            }
        }
        Message::OpenPeerPanel(chat_id) => {
            if state.open_chat_id == Some(chat_id)
                && state
                    .chat(chat_id)
                    .is_some_and(|chat| chat.kind != crate::domain::ChatKind::Channel)
            {
                let request_id = state.action_request_id();
                state.peer_panel = Some(PeerPanel {
                    chat_id,
                    request_id,
                    data: None,
                    members: None,
                    member_offset: 0,
                    members_request: None,
                });
                state.peer_image.reset();
                let backend = state.backend.clone();
                return Task::perform(
                    async move { backend.load_peer_details(chat_id, request_id).await },
                    move |result| {
                        if result.is_err() {
                            Message::PeerRequestFailed {
                                chat_id,
                                request_id,
                            }
                        } else {
                            Message::DraftCommandQueued
                        }
                    },
                );
            }
        }
        Message::ClosePeerPanel => {
            state.peer_panel = None;
            state.peer_image.reset();
            return focus_conversation(state);
        }
        Message::LoadGroupPage(offset) => {
            let request_id = state.action_request_id();
            if let Some(panel) = &mut state.peer_panel
                && state.open_chat_id == Some(panel.chat_id)
                && panel.members_request.is_none()
                && panel
                    .data
                    .as_ref()
                    .and_then(|result| result.as_ref().ok())
                    .and_then(|peer| peer.group.as_ref())
                    .is_some_and(|group| group.can_list_members)
            {
                let chat_id = panel.chat_id;
                panel.members = None;
                panel.member_offset = offset.max(0);
                panel.members_request = Some(request_id);
                let backend = state.backend.clone();
                return Task::perform(
                    async move {
                        backend
                            .load_group_members(chat_id, offset.max(0), request_id)
                            .await
                    },
                    move |result| {
                        if result.is_err() {
                            Message::GroupPageFailed {
                                chat_id,
                                request_id,
                            }
                        } else {
                            Message::DraftCommandQueued
                        }
                    },
                );
            }
        }
        Message::GroupPageFailed {
            chat_id,
            request_id,
        } => {
            return update(
                state,
                Message::BackendEvent(BackendEvent::GroupMembersLoaded {
                    chat_id,
                    request_id,
                    result: Err("Telegram is unavailable."),
                }),
            );
        }
        Message::BackendEvent(BackendEvent::GroupMembersLoaded {
            chat_id,
            request_id,
            result,
        }) => {
            if let Some(panel) = &mut state.peer_panel
                && state.open_chat_id == Some(chat_id)
                && panel.chat_id == chat_id
                && panel.members_request == Some(request_id)
            {
                panel.members_request = None;
                panel.members = Some(result);
            }
        }
        Message::PeerRequestFailed {
            chat_id,
            request_id,
        } => {
            return update(
                state,
                Message::BackendEvent(BackendEvent::PeerDetailsLoaded {
                    address: chat_id,
                    request_id,
                    result: Err("Telegram is unavailable."),
                }),
            );
        }
        Message::BackendEvent(BackendEvent::PeerDetailsLoaded {
            address,
            request_id,
            result,
        }) => {
            if state.open_chat_id == Some(address)
                && let Some(panel) = &mut state.peer_panel
                && panel.chat_id == address
                && panel.request_id == request_id
            {
                state.peer_image.wanted = result
                    .as_ref()
                    .ok()
                    .and_then(|peer| peer.avatar_file_id)
                    .map(avatar_source)
                    .into_iter()
                    .collect();
                let members = result
                    .as_ref()
                    .ok()
                    .and_then(|data| data.group.as_ref())
                    .is_some_and(|group| group.can_list_members);
                panel.data = Some(result);
                let image = request_visible_images(state, VisibleImageScope::PeerAvatar);
                return if members {
                    Task::batch([image, update(state, Message::LoadGroupPage(0))])
                } else {
                    image
                };
            }
        }
        Message::BackendEvent(BackendEvent::OpenChatSummary(summary)) => {
            if state.open_chat_id == Some(summary.id) {
                if let Some(existing) = &mut state.open_chat_summary {
                    update_chat_summary(existing, summary);
                } else {
                    if state.history_loading
                        && summary.unread_count > 0
                        && summary.last_read_inbox_message_id > 0
                    {
                        state.unread_snapshot = Some(summary.last_read_inbox_message_id);
                    }
                    state.open_chat_summary = Some(summary);
                }
                return update_mute_deadline(state);
            }
        }
        Message::BackendEvent(BackendEvent::LocatedHistory { request, result }) => {
            if state.history_location == Some(request) {
                state.history_location = None;
                state.history_open_request = None;
                state.history_loading = false;
                match result {
                    Ok(HistoryWindow {
                        messages,
                        has_older,
                        has_newer,
                    }) => {
                        replace_history_window(state, messages);
                        state.has_older_messages = has_older;
                        state.has_newer_messages = has_newer;
                        state.history_highlight = Some((request.address, Instant::now()));
                        state.history_viewport = None;
                        state.history_end_revision = state.history_end_revision.wrapping_add(1);
                        return refresh_reply_previews(state);
                    }
                    Err(error) => state.history_error = Some(error.into()),
                }
            }
        }
        Message::BackendEvent(BackendEvent::SearchFinished { request_id, result }) => {
            if finish_search(state, request_id, result) {
                return iced::widget::operation::snap_to(
                    "search-results",
                    iced::widget::scrollable::RelativeOffset::START,
                );
            }
        }
        Message::BackendEvent(BackendEvent::ChatHistoryLoaded {
            chat_id,
            request_id,
            messages,
            has_older_messages,
        }) => {
            if state.open_chat_id == Some(chat_id)
                && state.history_open_request == Some(request_id)
                && state.history_location.is_none()
            {
                state.message_menu = None;
                state.history_open_request = None;
                if state.has_newer_messages {
                    replace_history_window(state, messages);
                    state.history_end_revision = state.history_end_revision.wrapping_add(1);
                } else {
                    merge_history_page(&mut state.messages, messages);
                }
                state.history_loading = false;
                state.retry_history_on_failure = false;
                state.history_error = None;
                state.has_older_messages = has_older_messages;
                state.has_newer_messages = false;
                state.history_request = None;
                state.history_failed = None;
                state.history_viewport = None;
                trim_history(state, HistoryEdge::Newer);
                tracing::debug!(target: "tg_desktop_rs::perf", event = "history_ready");
                return refresh_reply_previews(state);
            }
        }
        Message::BackendEvent(BackendEvent::HistoryPageLoaded {
            request_id,
            messages,
            has_more,
        }) => {
            if let Some((_, edge)) = state.history_request.filter(|(id, _)| *id == request_id) {
                state.history_request = None;
                state.retry_history_on_failure = false;
                state.history_error = None;
                // If the user moved across the window while the request was in
                // flight, leave that viewport intact and reload the page later.
                if state.messages.len() + messages.len() > HISTORY_CACHE_LIMIT
                    && state
                        .history_viewport
                        .is_some_and(|viewport| !viewport.near(edge))
                {
                    return Task::none();
                }
                match edge {
                    HistoryEdge::Older => state.has_older_messages = has_more,
                    HistoryEdge::Newer => state.has_newer_messages = has_more,
                }
                if !messages.is_empty() {
                    state
                        .history_pins
                        .retain(|pin| messages.iter().all(|message| message.id != pin.id));
                    merge_history_page(&mut state.messages, messages);
                    trim_history(state, edge);
                    return refresh_reply_previews(state);
                }
            }
        }
        Message::BackendEvent(BackendEvent::HistoryPageFailed {
            request_id,
            message,
        }) => {
            return fail_history_page(state, request_id, message);
        }
        Message::BackendEvent(BackendEvent::ChatHistoryError {
            chat_id,
            request_id,
            message,
        }) => {
            if state.open_chat_id == Some(chat_id)
                && state.history_location.is_none()
                && state.history_open_request == Some(request_id)
            {
                state.history_open_request = None;
                state.history_loading = false;
                state.history_error = Some(message);
                if std::mem::take(&mut state.retry_history_on_failure) {
                    return retry_open_history(state);
                }
            }
        }
        Message::BackendEvent(BackendEvent::NewMessage { chat_id, message }) => {
            if state.open_chat_id == Some(chat_id) {
                insert_live_message(state, message);
                return refresh_reply_previews(state);
            }
        }
        Message::BackendEvent(BackendEvent::MessageSendResolved {
            chat_id,
            old_message_id,
            local_message_id,
            message,
        }) => {
            let draft_task = local_message_id.map_or_else(Task::none, |id| {
                finish_voice_send(
                    state,
                    chat_id,
                    id,
                    message.send_status == crate::domain::SendStatus::Sent,
                );
                finish_draft_send(
                    state,
                    chat_id,
                    id,
                    message.send_status == crate::domain::SendStatus::Sent,
                )
            });
            if state.open_chat_id == Some(chat_id) {
                if let Some(local_id) = local_message_id {
                    state.pending_sends.remove(&local_id);
                }
                state.messages.retain(|existing| {
                    existing.id != old_message_id && Some(existing.id) != local_message_id
                });
                insert_live_message(state, *message);
                return Task::batch([draft_task, refresh_reply_previews(state)]);
            }
            return draft_task;
        }
        Message::BackendEvent(BackendEvent::MessageSendRejected {
            chat_id,
            message_id,
            reason,
        }) => {
            if state.open_chat_id == Some(chat_id) {
                mark_send_failed(state, message_id, reason);
            }
            finish_voice_send(state, chat_id, message_id, false);
            return finish_draft_send(state, chat_id, message_id, false);
        }
        Message::BackendEvent(BackendEvent::MessagePinChanged { address, pinned }) => {
            if state.open_chat_id == Some(address.chat_id) {
                for message in state.messages.iter_mut().chain(&mut state.history_pins) {
                    if message.id == address.message_id {
                        message.is_pinned = pinned;
                    }
                }
                return refresh_message_pins(state, address.chat_id);
            }
        }
        Message::BackendEvent(BackendEvent::MessagePinFinished { request_id, result }) => {
            if state.pinned.mutation == Some(request_id) {
                state.pinned.mutation = None;
                state.pinned.error = result.err();
                if state.pinned.error.is_none()
                    && let Some(chat_id) = state.open_chat_id
                {
                    return refresh_message_pins(state, chat_id);
                }
            }
        }
        Message::BackendEvent(BackendEvent::PinnedBannerLoaded {
            chat_id,
            request_id,
            message,
        }) => {
            if state.open_chat_id == Some(chat_id)
                && state.pinned.banner_request == Some(request_id)
            {
                state.pinned.banner = message;
                state.pinned.banner_request = None;
            }
        }
        Message::BackendEvent(BackendEvent::PinnedPageLoaded {
            chat_id,
            request_id,
            result,
        }) => {
            if state.open_chat_id == Some(chat_id) && state.pinned.page_request == Some(request_id)
            {
                state.pinned.page = Some(result);
                state.pinned.page_request = None;
            }
        }
        Message::PinnedRequestFailed { request_id, from } => {
            if from.is_some() && state.pinned.page_request == Some(request_id) {
                state.pinned.page = Some(Err("Telegram is unavailable."));
                state.pinned.page_request = None;
            }
        }
        Message::OpenPinnedPage(from) => {
            if let Some(chat_id) = state.open_chat_id {
                state.pinned.list_open = true;
                state.pinned.page = None;
                state.pinned.from = from;
                return request_message_pins(state, chat_id, Some(from));
            }
        }
        Message::ClosePinnedPage => {
            state.pinned.list_open = false;
            state.pinned.page_request = None;
            state.pinned.page = None;
        }
        Message::JumpToPinned(message_id) => {
            if let Some(chat_id) = state.open_chat_id {
                state.pinned.list_open = false;
                state.pinned.page_request = None;
                state.pinned.page = None;
                return update(
                    state,
                    Message::GoToReply(MessageAddress {
                        chat_id,
                        message_id,
                    }),
                );
            }
        }
        Message::ToggleMessagePin => {
            if state.pinned.mutation.is_none()
                && let (Some(chat_id), Some(menu)) = (state.open_chat_id, state.message_menu)
                && menu.actions.can_pin
                && let Some(message) = state.referenceable_message(menu.message_id)
            {
                let pin = !message.is_pinned;
                let request_id = state.action_request_id();
                state.message_menu = None;
                state.pinned.error = None;
                state.pinned.mutation = Some(request_id);
                return request_message_action(
                    state,
                    request_id,
                    MessageAddress {
                        chat_id,
                        message_id: menu.message_id,
                    },
                    MessageAction::Pin(pin),
                );
            }
        }
        Message::BackendEvent(BackendEvent::MessageActionsLoaded { request_id, result }) => {
            apply_message_actions(state, request_id, result);
        }
        Message::BackendEvent(BackendEvent::MessageMutationFinished { request_id, result }) => {
            finish_message_mutation(state, request_id, result);
        }
        Message::BackendEvent(BackendEvent::ReactionChoicesLoaded { request_id, result }) => {
            apply_reaction_choices(state, request_id, result);
        }
        Message::BackendEvent(BackendEvent::ReactionFinished { request_id, result }) => {
            finish_reaction(state, request_id, result);
        }
        Message::BackendEvent(BackendEvent::ChatReactionChoicesChanged(chat_id)) => {
            if state.open_chat_id == Some(chat_id) && state.reaction_menu.is_some() {
                return update(state, Message::OpenReactionMenu);
            }
        }
        Message::BackendEvent(BackendEvent::MessageReactionsChanged { address, reactions }) => {
            if state.open_chat_id == Some(address.chat_id) {
                for message in state.messages.iter_mut().chain(&mut state.history_pins) {
                    if message.id == address.message_id {
                        message.reactions = reactions.clone();
                    }
                }
                if state
                    .message_menu
                    .is_some_and(|menu| menu.message_id == address.message_id)
                    && state.reaction_menu.is_some()
                    && state.pending_reaction.is_none()
                {
                    return update(state, Message::OpenReactionMenu);
                }
            }
        }
        Message::BackendEvent(BackendEvent::MessageContentChanged { address, body }) => {
            for chat in state
                .chat_entries_mut(address.chat_id)
                .filter(|chat| chat.last_message_id == Some(address.message_id))
            {
                chat.last_message_preview = MessagePreview::content_snippet(
                    &body.text,
                    &body.text_runs,
                    body.media.as_ref(),
                )
                .into();
            }
            if !state.history_pins.is_empty() {
                apply_message_content(
                    &mut state.history_pins,
                    state.open_chat_id,
                    address,
                    body.clone(),
                );
            }
            apply_message_content(&mut state.messages, state.open_chat_id, address, body);
            if state.media_viewer.as_ref().is_some_and(|viewer| {
                viewer.address == address
                    && viewable_media(state, address).and_then(|media| media.viewer)
                        != Some(viewer.source)
            }) {
                close_media_view(state);
            }
        }
        Message::BackendEvent(BackendEvent::MessageEdited(address)) => {
            if state.open_chat_id == Some(address.chat_id)
                && let Some(message) = state
                    .messages
                    .iter_mut()
                    .chain(&mut state.history_pins)
                    .find(|message| message.id == address.message_id)
            {
                message.is_edited = true;
                message.spoilers_revealed = false;
            }
        }
        Message::BackendEvent(BackendEvent::MessagesDeleted {
            chat_id,
            mut message_ids,
        }) => {
            message_ids.sort_unstable();
            let deleted = |id: i64| message_ids.binary_search(&id).is_ok();
            if state.media_viewer.as_ref().is_some_and(|viewer| {
                viewer.address.chat_id == chat_id && deleted(viewer.address.message_id)
            }) {
                close_media_view(state);
            }
            apply_message_deletion(&mut state.messages, state.open_chat_id, chat_id, deleted);
            apply_message_deletion(
                &mut state.history_pins,
                state.open_chat_id,
                chat_id,
                deleted,
            );
            if state.open_chat_id == Some(chat_id) {
                if state
                    .message_menu
                    .is_some_and(|menu| deleted(menu.message_id))
                {
                    state.message_menu = None;
                }
                if state.reply_to.is_some_and(deleted) {
                    state.reply_to = None;
                }
                if state
                    .edit
                    .as_ref()
                    .is_some_and(|edit| deleted(edit.message_id))
                {
                    restore_composer(state);
                    state.message_action_error = None;
                }
                if state
                    .delete_confirmation
                    .as_ref()
                    .is_some_and(|confirmation| deleted(confirmation.message_id))
                {
                    state.delete_confirmation = None;
                    state.message_action_error = None;
                }
                if state
                    .forward_selection
                    .as_ref()
                    .is_some_and(|selection| deleted(selection.message_id))
                {
                    state.forward_selection = None;
                    state.forward_chat_summary = None;
                }
            }
        }
        Message::BackendEvent(BackendEvent::ReplyPreviewsLoaded { chat_id, previews }) => {
            state.reply_lookup_pending = false;
            if state.open_chat_id == Some(chat_id) {
                apply_reply_previews(&mut state.messages, previews);
            }
            return refresh_reply_previews(state);
        }
        Message::BackendEvent(BackendEvent::ForwardFinished {
            result,
            discarded_message,
        }) => {
            if let Some((chat_id, message_id)) = discarded_message
                && state.open_chat_id == Some(chat_id)
            {
                state.messages.retain(|message| message.id != message_id);
            }
            state.forward_pending = false;
            state.forward_status = Some(match result {
                Ok(()) => {
                    state.forward_selection = None;
                    state.forward_chat_summary = None;
                    "Message forwarded.".into()
                }
                Err(error) => error,
            });
        }
        Message::Initialized(Ok(())) => {}
        Message::Initialized(Err(error)) => {
            tracing::error!(%error, "Telegram backend initialization command failed");
        }
        Message::PhoneChanged(value) => {
            state.phone = value;
            state.authorization_error = None;
        }
        Message::CodeChanged(value) => {
            state.code = value;
            state.authorization_error = None;
        }
        Message::PasswordChanged(value) => {
            state.password = value;
            state.authorization_error = None;
        }
        Message::SubmitPhone => {
            let stage = AuthorizationState::WaitPhoneNumber;
            if state.authorization_state != Some(stage)
                || state.authorization_pending.is_some()
                || state.phone.trim().is_empty()
            {
                return Task::none();
            }
            state.authorization_pending = Some(stage);
            tracing::debug!(target: "tg_desktop_rs::perf", event = "auth_submit");
            state.authorization_error = None;
            let backend = state.backend.clone();
            let phone = state.phone.trim().to_owned();
            return Task::perform(
                async move { backend.submit_phone(phone).await },
                move |result| Message::AuthorizationCommandSent(stage, result),
            );
        }
        Message::SubmitCode => {
            let stage = AuthorizationState::WaitCode;
            if state.authorization_state != Some(stage)
                || state.authorization_pending.is_some()
                || state.code.trim().is_empty()
            {
                return Task::none();
            }
            state.authorization_pending = Some(stage);
            tracing::debug!(target: "tg_desktop_rs::perf", event = "auth_submit");
            state.authorization_error = None;
            let backend = state.backend.clone();
            let code = state.code.trim().to_owned();
            return Task::perform(
                async move { backend.submit_code(code).await },
                move |result| Message::AuthorizationCommandSent(stage, result),
            );
        }
        Message::SubmitPassword => {
            let stage = AuthorizationState::WaitPassword;
            if state.authorization_state != Some(stage)
                || state.authorization_pending.is_some()
                || state.password.trim().is_empty()
            {
                return Task::none();
            }
            state.authorization_pending = Some(stage);
            tracing::debug!(target: "tg_desktop_rs::perf", event = "auth_submit");
            state.authorization_error = None;
            let backend = state.backend.clone();
            let password = state.password.clone();
            state.password.clear();
            return Task::perform(
                async move { backend.submit_password(password).await },
                move |result| Message::AuthorizationCommandSent(stage, result),
            );
        }
        Message::LogOut => {
            state.message_menu = None;
            if state.authorization_state == Some(AuthorizationState::Ready) && !state.logout_pending
            {
                state.logout_pending = true;
                state.authorization_error = None;
                let backend = state.backend.clone();
                return Task::perform(
                    async move { backend.log_out().await },
                    Message::LogoutCommandSent,
                );
            }
        }
        Message::LogoutCommandSent(Err(error)) => {
            state.logout_pending = false;
            state.authorization_error = Some(error.to_string());
        }
        Message::LogoutCommandSent(Ok(())) => {}
        Message::ChatsScrolled(viewport) => {
            state.chat_pages.viewport = Some(viewport);
            if state.chat_pages.error.is_none() {
                if viewport.near_start && state.chat_pages.first_offset > 0 {
                    return request_previous_chat_page(state);
                }
                if viewport.near_end {
                    return request_next_chat_page(state);
                }
            }
        }
        Message::RetryChatPage => {
            return retry_chat_page(state);
        }
        Message::ChatPageQueued { request_id, result } => {
            if let Err(error) = result {
                return fail_chat_page(state, request_id, error.to_string());
            }
        }
        Message::OpenChat(chat_id) => {
            state.search = None;
            state.reference_timestamp = current_unix_timestamp();
            return open_conversation(state, chat_id, None);
        }
        Message::OpenSearch(scope) => {
            if state.authorization_state != Some(AuthorizationState::Ready)
                || state.media_viewer.is_some()
                || state.delete_confirmation.is_some()
            {
                return Task::none();
            }
            state.account_menu = false;
            state.message_menu = None;
            state.emoji_picker = None;
            if state
                .search
                .as_ref()
                .is_some_and(|search| search.scope == scope)
            {
                return iced::widget::operation::focus("sidebar-search");
            }
            state.search = Some(Search {
                scope,
                query: String::new(),
                page: None,
                error: None,
                pending: None,
            });
            state.avatars.reset();
            return iced::widget::operation::focus("sidebar-search");
        }
        Message::SearchChanged(query) => {
            if state.search.is_none() {
                let task = update(state, Message::OpenSearch(SearchScope::Global));
                if let Some(search) = &mut state.search {
                    search.query = query.chars().take(256).collect();
                }
                return task;
            }
            if let Some(search) = &mut state.search {
                search.query = query.chars().take(256).collect();
                search.pending = None;
                search.page = None;
                search.error = None;
            }
        }
        Message::SubmitSearch => return request_search(state, false),
        Message::NextSearchPage => return request_search(state, true),
        Message::CloseSearch => {
            state.search = None;
            return restore_chat_scroll(state, state.chat_pages.viewport)
                .chain(iced::widget::operation::focus("sidebar-search"));
        }
        Message::SearchQueued {
            request_id,
            result: Err(_),
        } => {
            finish_search(state, request_id, Err("Telegram is unavailable."));
        }
        Message::SearchQueued { result: Ok(()), .. } => {}
        Message::OpenSearchHit {
            chat_id,
            message_id,
        } => {
            state.search = None;
            return open_conversation(state, chat_id, message_id);
        }
        Message::ChatOpenCommandSent {
            chat_id,
            request_id,
            result: Err(error),
        } if state.open_chat_id == Some(chat_id)
            && state.history_open_request == Some(request_id) =>
        {
            state.history_location = None;
            state.history_open_request = None;
            state.history_loading = false;
            state.history_error = Some(error.to_string());
            if std::mem::take(&mut state.retry_history_on_failure) {
                return retry_open_history(state);
            }
        }
        Message::ChatOpenCommandSent { .. } => {}
        Message::WindowFocusChanged(focused) => {
            state.window_focused = focused;
            if focused {
                state.history_read.failed_through = 0;
                state.reference_timestamp = current_unix_timestamp();
            } else {
                state.history_read.viewed_through = 0;
                state.message_menu = None;
                state.account_menu = false;
                state.sidebar_drag = None;
                state.ime_preedit = false;
            }
        }
        Message::HistoryReadBoundary(address) => {
            if let Some(chat) = state.chat(address.chat_id)
                && state
                    .read_after(chat)
                    .is_some_and(|after| address.message_id > after)
                && state.messages.iter().any(|message| {
                    message.id == address.message_id
                        && message.can_reference
                        && !message.is_outgoing
                })
            {
                state.history_read.viewed_through =
                    state.history_read.viewed_through.max(address.message_id);
                return request_read_receipt(state);
            }
        }
        Message::ReadReceiptQueued { request_id, result } => {
            if result.is_err() {
                return finish_read_receipt(state, request_id, false);
            }
        }
        Message::VisibleChatAvatarsChanged(files) => {
            if state.authorization_state != Some(AuthorizationState::Ready) {
                return Task::none();
            }
            state.avatars.wanted = files
                .into_iter()
                .take(AVATAR_VISIBLE_LIMIT)
                .map(avatar_source)
                .collect();
            state
                .avatars
                .images
                .retain(|source, _| state.avatars.wanted.contains(source));
            return request_visible_images(state, VisibleImageScope::ChatAvatars);
        }
        Message::VisibleMediaChanged { chat_id, sources } => {
            if state.open_chat_id == Some(chat_id) {
                state.media.wanted = sources.into_iter().take(MEDIA_VISIBLE_LIMIT).collect();
                state
                    .media
                    .images
                    .retain(|source, _| state.media.wanted.contains(source));
                return request_visible_media(state);
            }
        }
        Message::BackendEvent(BackendEvent::MediaPreviewLoaded { request_id, pixels }) => {
            return finish_media_request(state, request_id, pixels);
        }
        Message::MediaPreviewQueued {
            request_id,
            result: Err(_),
        } => {
            return finish_media_request(state, request_id, None);
        }
        Message::MediaPreviewQueued { result: Ok(()), .. } => {}
        Message::DownloadDocument(address) => {
            if state.document_job.is_none()
                && state.open_chat_id == Some(address.chat_id)
                && let Some(message) = state.referenceable_message(address.message_id)
                && message.can_save
                && !message.media_protected
                && let Some(document) = message
                    .media
                    .as_ref()
                    .filter(|media| !media.hidden)
                    .and_then(|media| media.document.as_deref())
                && let Some(file_id) = document.file_id
            {
                let total = document.size;
                let request_id = state.action_request_id();
                let (cancel, cancellation) = watch::channel(());
                state.document_result = None;
                state.document_job = Some(PendingDocument {
                    address,
                    request_id,
                    progress: DownloadProgress {
                        downloaded: 0,
                        total,
                    },
                    cancel: Some(cancel),
                });
                let backend = state.backend.clone();
                return Task::perform(
                    async move {
                        backend
                            .download_document(request_id, address, file_id, cancellation)
                            .await
                    },
                    move |result| Message::DocumentQueued { request_id, result },
                );
            }
        }
        Message::CancelDocument(address) => {
            if let Some(job) = &mut state.document_job
                && job.address == address
            {
                job.cancel = None;
            }
        }
        Message::DocumentQueued {
            request_id,
            result: Err(_),
        } => {
            finish_document(state, request_id, Err("Telegram is unavailable."));
        }
        Message::DocumentQueued { result: Ok(()), .. } => {}
        Message::BackendEvent(BackendEvent::DocumentProgress {
            request_id,
            progress,
        }) => {
            if let Some(job) = &mut state.document_job
                && job.request_id == request_id
                && job.cancel.is_some()
            {
                job.progress = progress;
            }
        }
        Message::BackendEvent(BackendEvent::DocumentFinished { request_id, result }) => {
            finish_document(state, request_id, result);
        }
        Message::OpenLink(address, index) => {
            if state.open_chat_id == Some(address.chat_id)
                && let Some(message) = state.referenceable_message(address.message_id)
                && let Some(link) = message.links.get(index)
                && (message.spoilers_revealed || !link.hidden(&message.text_runs))
            {
                return open_link(state, link.target.clone());
            }
        }
        Message::LinkQueued {
            request_id,
            result: Err(_),
        } => {
            if finish_link(state, request_id) {
                state.link_error = Some("Telegram is unavailable.");
            }
        }
        Message::LinkQueued { result: Ok(()), .. } => {}
        Message::WebLinkFinished(opened) => {
            state.web_link_pending = false;
            if !opened {
                state.link_error = Some("Could not open this link in the default browser.");
            }
        }
        Message::BackendEvent(BackendEvent::LinkResolved { request_id, result }) => {
            if finish_link(state, request_id) {
                match result {
                    Ok(target) => {
                        state.search = None;
                        return open_conversation(state, target.chat_id, target.message_id);
                    }
                    Err(error) => state.link_error = Some(error),
                }
            }
        }
        Message::DismissLinkError => state.link_error = None,
        Message::OpenMedia(address) => {
            if state.media_viewer().is_none()
                && let Some(source) = viewable_media(state, address).and_then(|media| media.viewer)
            {
                close_media_view(state);
                let video_target = if matches!(source, MediaViewSource::Voice { .. }) {
                    state.video.target
                } else {
                    None
                };
                state.video.select(video_target);
                state.emoji_picker = None;
                state.account_menu = false;
                state.message_menu = None;
                state.media_viewer = Some(MediaViewer {
                    address,
                    source,
                    status: if matches!(source, MediaViewSource::Photo { file_id: None }) {
                        MediaViewerStatus::ShowingPhoto
                    } else {
                        MediaViewerStatus::Waiting
                    },
                    video: VideoTimeline::default(),
                    frame_number: 0,
                    image: None,
                });
                return request_media_view(state);
            }
        }
        Message::StopVoice(address) => {
            if state
                .voice_status(address)
                .is_some_and(|status| !matches!(status, MediaViewerStatus::Failed(_)))
            {
                close_media_view(state);
                return request_video_preview(state);
            }
        }
        Message::CloseMedia => {
            close_media_view(state);
            return focus_conversation(state);
        }
        Message::ToggleVideoPause => {
            if let Some((viewer, controls)) = video_view_controls(state) {
                controls.send_modify(|desired| {
                    desired.paused = !desired.paused && !viewer.video.ended;
                });
            }
        }
        Message::SeekVideo(position_ms) => {
            if let Some((viewer, controls)) = video_view_controls(state) {
                controls.send_modify(|desired| {
                    let sequence = desired
                        .seek
                        .map_or(0, |(sequence, _)| sequence.wrapping_add(1));
                    desired.seek = Some((sequence, position_ms.min(viewer.video.duration_ms)));
                });
            }
        }
        Message::VideoViewUpdated(request_id) => {
            if let Some(job) = &mut state.media_view_job
                && job.request_id == request_id
                && job.cancel.is_some()
                && let Some(frames) = &mut job.frames
                && let Some(viewer) = &mut state.media_viewer
            {
                let update = frames.borrow_and_update().clone();
                viewer.video = update.timeline;
                if viewer.frame_number != update.frame_number
                    && let Some(pixels) = update.frame
                {
                    viewer.frame_number = update.frame_number;
                    viewer.status = MediaViewerStatus::Transferring(MediaViewProgress::Playing);
                    viewer.image = Some(image::Handle::from_rgba(
                        pixels.width,
                        pixels.height,
                        iced::advanced::graphics::core::Bytes::from_owner(pixels),
                    ));
                }
            }
        }
        Message::MediaViewQueued {
            request_id,
            result: Err(_),
        } => {
            return finish_media_view(state, request_id, Err("The backend is unavailable."));
        }
        Message::MediaViewQueued { result: Ok(()), .. } => {}
        Message::BackendEvent(BackendEvent::MediaViewProgress {
            request_id,
            progress,
        }) => {
            if state
                .media_view_job
                .as_ref()
                .is_some_and(|job| job.request_id == request_id && job.cancel.is_some())
                && let Some(viewer) = &mut state.media_viewer
                && !matches!(
                    viewer.status,
                    MediaViewerStatus::Transferring(MediaViewProgress::Playing)
                )
            {
                viewer.status = MediaViewerStatus::Transferring(progress);
            }
        }
        Message::BackendEvent(BackendEvent::MediaViewFinished { request_id, result }) => {
            return finish_media_view(state, request_id, result);
        }
        Message::VisibleVideoChanged { chat_id, target } => {
            if state.open_chat_id == Some(chat_id)
                && state.media_viewer().is_none()
                && state.video.target != target
            {
                state.video.select(target);
                return request_video_preview(state);
            }
        }
        Message::BackendEvent(BackendEvent::VideoPreviewLoaded { request_id, frames }) => {
            return finish_video_preview(state, request_id, frames);
        }
        Message::VideoPreviewQueued {
            request_id,
            result: Err(_),
        } => {
            return finish_video_preview(state, request_id, Vec::new());
        }
        Message::VideoPreviewQueued { result: Ok(()), .. } => {}
        Message::VideoFrameDue(now) => {
            if state
                .video
                .next_frame
                .is_some_and(|deadline| now >= deadline)
            {
                state.video.frame = (state.video.frame + 1) % state.video.frames.len();
                state.video.next_frame = Some(now + VIDEO_FRAME_INTERVAL);
            }
        }
        Message::RetryHistory => return retry_open_history(state),
        Message::JumpToLatest => {
            if let Some(chat_id) = state.open_chat_id
                && !state.history_loading
            {
                state.jump_to_latest = false;
                state.history_highlight = None;
                if state.has_newer_messages || state.history_location.is_some() {
                    return open_conversation(state, chat_id, None);
                }
                state.history_end_revision = state.history_end_revision.wrapping_add(1);
            }
        }
        Message::GoToReply(address) => {
            if state.open_chat_id == Some(address.chat_id) && address.message_id > 0 {
                if state
                    .messages
                    .iter()
                    .any(|message| message.id == address.message_id)
                {
                    state.history_highlight = Some((address, Instant::now()));
                    state.history_end_revision = state.history_end_revision.wrapping_add(1);
                } else {
                    return open_conversation(state, address.chat_id, Some(address.message_id));
                }
            }
        }
        Message::HistoryScrolled(viewport) => {
            if state.open_chat_id == Some(viewport.chat_id) {
                state.history_viewport = Some(viewport);
                state.jump_to_latest =
                    viewport.remaining_y > if state.jump_to_latest { 48.0 } else { 96.0 };
                if viewport.direction.is_some() {
                    tracing::debug!(target: "tg_desktop_rs::perf", event = "scroll_applied");
                    state.message_menu = None;
                }
                if viewport.near(HistoryEdge::Older) && state.has_older_messages {
                    return request_history_page(state, viewport, HistoryEdge::Older);
                }
                if viewport.near(HistoryEdge::Newer) && state.has_newer_messages {
                    return request_history_page(state, viewport, HistoryEdge::Newer);
                }
            }
        }
        Message::HistoryPageQueued { request_id, result } => {
            if let Err(error) = result {
                return fail_history_page(state, request_id, error.to_string());
            }
        }
        Message::ComposerAction(action) => {
            if state.delete_confirmation.is_none()
                && !(state.edit.is_some() && state.mutation_pending())
            {
                let is_edit = matches!(&action, text_editor::Action::Edit(_));
                state.composer.perform(action);
                if is_edit {
                    state.refresh_composer_has_text();
                    tracing::debug!(target: "tg_desktop_rs::perf", event = "typing_applied");
                }
                state.send_error = None;
                if state.edit.is_some() {
                    state.message_action_error = None;
                } else if is_edit {
                    return save_composer_draft(state);
                }
            }
        }
        Message::OpenMessageMenu {
            chat_id,
            message_id,
            position,
        } => {
            if state.open_chat_id == Some(chat_id)
                && state.delete_confirmation.is_none()
                && state.referenceable_message(message_id).is_some()
            {
                let request_id = Some(state.action_request_id());
                if request_id.is_some() {
                    state.message_action_error = None;
                }
                state.reaction_menu = None;
                state.message_menu = Some(MessageMenu {
                    message_id,
                    position,
                    actions: MessageActions::default(),
                    request_id,
                });
                if let Some(request_id) = request_id {
                    return request_message_action(
                        state,
                        request_id,
                        MessageAddress {
                            chat_id,
                            message_id,
                        },
                        MessageAction::Inspect,
                    );
                }
            }
        }
        Message::RevealSpoilers(address) => {
            if state.open_chat_id == Some(address.chat_id)
                && let Some(message) = state
                    .messages
                    .iter_mut()
                    .find(|message| message.id == address.message_id)
                && message
                    .text_runs
                    .iter()
                    .any(|run| run.style.contains(TextStyle::SPOILER))
            {
                message.spoilers_revealed = true;
            }
        }
        Message::DismissMessageMenu => {
            state.message_menu = None;
            state.reaction_menu = None;
        }
        Message::OpenReactionMenu => {
            if let (Some(chat_id), Some(menu)) = (state.open_chat_id, state.message_menu) {
                let request_id = state.action_request_id();
                state.reaction_menu = Some(ReactionMenu {
                    request_id,
                    choices: None,
                });
                return request_message_action(
                    state,
                    request_id,
                    MessageAddress {
                        chat_id,
                        message_id: menu.message_id,
                    },
                    MessageAction::InspectReactions,
                );
            }
        }
        Message::ToggleReaction(address, kind) => {
            if state.pending_reaction.is_none()
                && state.open_chat_id == Some(address.chat_id)
                && kind != ReactionKind::Paid
                && let Some(message) = state.referenceable_message(address.message_id)
            {
                let chosen = message
                    .reactions
                    .iter()
                    .any(|reaction| reaction.chosen && reaction.kind == kind);
                let offered = state
                    .message_menu
                    .is_some_and(|menu| menu.message_id == address.message_id)
                    && state
                        .reaction_menu
                        .as_ref()
                        .and_then(|menu| menu.choices.as_ref())
                        .is_some_and(|choices| {
                            choices
                                .as_ref()
                                .is_ok_and(|choices| choices.contains(&kind))
                        });
                if chosen || offered {
                    state.message_menu = None;
                    state.reaction_menu = None;
                    state.reaction_error = None;
                    let request_id = state.action_request_id();
                    state.pending_reaction = Some(PendingMutation {
                        request_id,
                        address,
                    });
                    return request_message_action(
                        state,
                        request_id,
                        address,
                        MessageAction::SetReaction { kind, add: !chosen },
                    );
                }
            }
        }
        Message::Escape => {
            if state.ime_preedit {
                return Task::none();
            }
            if state.attachment_review.is_some() || state.attachments_preparing() {
                return update(state, Message::CancelAttachmentReview);
            } else if state.pinned.list_open {
                return update(state, Message::ClosePinnedPage);
            } else if state.peer_panel.is_some() {
                return update(state, Message::ClosePeerPanel);
            } else if state.media_viewer.is_some() {
                close_media_view(state);
                return focus_conversation(state);
            } else if state.delete_confirmation.take().is_some() {
                state.message_action_error = None;
                return focus_conversation(state);
            } else if state.chat_menu.is_some() {
                return update(state, Message::CloseChatMenu);
            } else if state.account_menu {
                return update(state, Message::CloseAccountMenu);
            } else if state.message_menu.take().is_some() {
                return focus_conversation(state);
            } else if state.emoji_picker.is_some() {
                return update(state, Message::CloseEmoji);
            } else if state.voice.is_some() {
                return update(state, Message::CancelVoiceCapture);
            } else if let Some(drag) = state.sidebar_drag.take() {
                state.sidebar_preferred = drag.preferred;
            } else if state.search.is_some() {
                return update(state, Message::CloseSearch);
            } else if state.edit.is_some() && !state.mutation_pending() {
                return update(state, Message::CancelEdit);
            } else if state.reply_to.is_some() {
                return update(state, Message::CancelReply);
            }
        }
        Message::StartEdit(message_id) => {
            let actions = take_menu_actions(state, message_id);
            if actions.can_edit
                && !state.mutation_pending()
                && state.edit.is_none()
                && let Some(message) = state.referenceable_message(message_id)
                && message.is_outgoing
                && message.is_text
            {
                let edit_content = text_editor::Content::with_text(&message.text);
                state.clipboard_paste = None;
                state.edit = Some(EditSession {
                    message_id,
                    draft: std::mem::replace(&mut state.composer, edit_content),
                });
                state.refresh_composer_has_text();
                state.message_action_error = None;
                return iced::widget::operation::focus(CHAT_COMPOSER_ID);
            }
        }
        Message::CancelEdit => {
            if !state.mutation_pending() && state.edit.is_some() {
                restore_composer(state);
                state.message_action_error = None;
                return iced::widget::operation::focus(CHAT_COMPOSER_ID);
            }
        }
        Message::ShowDeleteConfirmation(message_id) => {
            let actions = take_menu_actions(state, message_id);
            if (actions.can_delete_for_self || actions.can_delete_for_everyone)
                && state.edit.is_none()
                && !state.mutation_pending()
                && state
                    .referenceable_message(message_id)
                    .is_some_and(|message| message.is_outgoing)
            {
                state.emoji_picker = None;
                state.delete_confirmation = Some(DeleteConfirmation {
                    message_id,
                    actions,
                });
                state.message_action_error = None;
            }
        }
        Message::ConfirmDelete(scope) => {
            if !state.mutation_pending()
                && let Some(chat_id) = state.open_chat_id
                && let Some(confirmation) = &state.delete_confirmation
                && confirmation.permits(scope)
            {
                let address = MessageAddress {
                    chat_id,
                    message_id: confirmation.message_id,
                };
                return start_message_mutation(state, address, MessageAction::Delete(scope));
            }
        }
        Message::CancelDelete => {
            state.delete_confirmation = None;
            state.message_action_error = None;
            return focus_conversation(state);
        }
        Message::ActionQueued { request_id, result } => {
            if let Err(error) = result {
                if state
                    .pending_mutation
                    .as_ref()
                    .is_some_and(|pending| pending.request_id == request_id)
                {
                    finish_message_mutation(state, request_id, Err(error.to_string()));
                } else if state.pinned.mutation == Some(request_id) {
                    state.pinned.mutation = None;
                    state.pinned.error = Some(error.to_string());
                } else {
                    finish_reaction(state, request_id, Err(error.to_string()));
                    apply_reaction_choices(state, request_id, Err(error.to_string()));
                    apply_message_actions(state, request_id, Err(error.to_string()));
                }
            }
        }
        Message::SelectReply(message_id) => {
            state.message_menu = None;
            if state.edit.is_none() && state.referenceable_message(message_id).is_some() {
                state.reply_to = Some(message_id);
                return iced::widget::operation::focus(CHAT_COMPOSER_ID);
            }
        }
        Message::CancelReply => state.reply_to = None,
        Message::ReplyLookupQueued(result) => {
            if result.is_err() {
                state.reply_lookup_pending = false;
                for message in &mut state.messages {
                    if let Some(reply) = message
                        .reply
                        .as_mut()
                        .filter(|reply| reply.preview.is_none())
                    {
                        reply.resolve(None);
                    }
                }
            }
        }
        Message::StartForward(message_id) => {
            state.message_menu = None;
            if !state.forward_pending && state.referenceable_message(message_id).is_some() {
                state.forward_status = None;
                state.forward_selection = Some(ForwardSelection {
                    message_id,
                    destination: None,
                });
            }
        }
        Message::SelectForwardDestination(chat_id) => {
            if state.can_forward_to(chat_id) && state.forward_selection.is_some() {
                state.forward_chat_summary = state.chat(chat_id).cloned();
                if let Some(selection) = &mut state.forward_selection {
                    selection.destination = Some(chat_id);
                }
                state.forward_status = None;
            }
        }
        Message::ConfirmForward => {
            let Some(from_chat_id) = state.open_chat_id else {
                return Task::none();
            };
            let Some(selection) = &state.forward_selection else {
                return Task::none();
            };
            let Some(to_chat_id) = selection.destination.filter(|id| state.can_forward_to(*id))
            else {
                return Task::none();
            };
            let message_id = selection.message_id;
            if state.referenceable_message(message_id).is_some() {
                state.forward_pending = true;
                state.forward_status = None;
                let backend = state.backend.clone();
                return Task::perform(
                    async move { backend.forward(from_chat_id, message_id, to_chat_id).await },
                    Message::ForwardQueued,
                );
            }
        }
        Message::CancelForward => {
            state.forward_selection = None;
            state.forward_chat_summary = None;
            state.forward_status = None;
        }
        Message::ForwardQueued(result) => {
            if let Err(error) = result {
                state.forward_pending = false;
                state.forward_status = Some(error.to_string());
            }
        }
        Message::ChooseAttachments => {
            if state.can_choose_attachments()
                && let Some(chat_id) = state.open_chat_id
            {
                state.attachment_picker = AttachmentPicker::Open(chat_id);
                state.emoji_picker = None;
                return Task::perform(choose_attachments(), Message::AttachmentsChosen);
            }
        }
        Message::AttachmentsChosen(result) => {
            let picker = std::mem::replace(&mut state.attachment_picker, AttachmentPicker::Closed);
            if !matches!(picker, AttachmentPicker::Open(chat_id) if state.open_chat_id == Some(chat_id))
                || (!state.send_permissions.documents && !state.send_permissions.photos)
            {
                return Task::none();
            }
            match result {
                Ok(paths) if !paths.is_empty() => {
                    return add_attachments(state, paths.into_iter().map(LocalAttachment::from));
                }
                Ok(_) => {}
                Err(error) => state.send_error = Some(error.to_string()),
            }
        }
        Message::AttachmentPreviews {
            request_id,
            mut pictures,
        } => {
            if !state
                .attachment_preview_request
                .as_ref()
                .is_some_and(|(active, _)| *active == request_id)
            {
                return Task::none();
            }
            state.attachment_preview_request = None;
            pictures.retain(|path, _| state.attachments.iter().any(|file| file.path() == path));
            if let Some(review) = &mut state.attachment_review {
                review.pictures.extend(pictures);
            } else if !pictures.is_empty()
                && !state.is_editing()
                && state.media_viewer.is_none()
                && state.delete_confirmation.is_none()
            {
                state.emoji_picker = None;
                state.ime_preedit = false;
                state.attachment_review = Some(AttachmentReview {
                    caption: text_editor::Content::with_text(&state.composer.text()),
                    as_document: !state.send_permissions.photos
                        || !pictures.values().any(|picture| picture.photo.is_some()),
                    pictures,
                });
            }
            return focus_conversation(state);
        }
        Message::AttachmentCaption(action) => {
            if let Some(review) = &mut state.attachment_review {
                review.caption.perform(action);
                state.send_error = None;
            }
        }
        Message::SendImagesAsDocuments(as_document) => {
            if state.can_change_photo_mode()
                && let Some(review) = &mut state.attachment_review
            {
                review.as_document = as_document;
            }
        }
        Message::CancelAttachmentReview => {
            if state.attachment_review.is_some() || state.attachments_preparing() {
                clear_attachments(state);
                state.send_error = None;
                state.ime_preedit = false;
                return focus_conversation(state);
            }
        }
        Message::PasteIntoComposer => {
            if state.can_paste_attachments() && state.clipboard_paste.is_none() {
                let request_id = state.action_request_id();
                state.clipboard_paste = Some(request_id);
                return iced::clipboard::read().then(move |text| {
                    Task::perform(read_clipboard_attachments(), move |files| {
                        Message::ClipboardPasteReady {
                            request_id,
                            files,
                            text,
                        }
                    })
                });
            }
        }
        Message::ClipboardPasteReady {
            request_id,
            files,
            text,
        } => {
            if state.clipboard_paste != Some(request_id) {
                return Task::none();
            }
            state.clipboard_paste = None;
            if state.is_editing()
                || state.delete_confirmation.is_some()
                || state.media_viewer.is_some()
            {
                return Task::none();
            }
            match files {
                Ok(paths) if paths.is_empty() => {
                    if let Some(text) = text {
                        let paste = text_editor::Action::Edit(text_editor::Edit::Paste(
                            std::sync::Arc::new(text),
                        ));
                        let message = if state.attachment_review.is_some() {
                            Message::AttachmentCaption(paste)
                        } else {
                            Message::ComposerAction(paste)
                        };
                        return update(state, message);
                    }
                }
                Ok(paths) if state.can_paste_attachments() => return add_attachments(state, paths),
                Err(error) if state.can_paste_attachments() => {
                    state.send_error = Some(error.to_string());
                }
                _ => {}
            }
        }
        Message::RemoveAttachment(index) => {
            if !state.is_editing() && index < state.attachments.len() {
                let removed = state.attachments.remove(index);
                if let Some(review) = &mut state.attachment_review {
                    review.pictures.remove(removed.path());
                    if state.attachments.is_empty() {
                        return update(state, Message::CancelAttachmentReview);
                    }
                }
                state.send_error = None;
            }
        }
        Message::Submit => {
            if state.delete_confirmation.is_some()
                || state.clipboard_paste.is_some()
                || state.attachment_preview_request.is_some()
                || matches!(state.attachment_picker, AttachmentPicker::Open(_))
            {
                return Task::none();
            }
            let Some(chat_id) = state.open_chat_id else {
                return Task::none();
            };
            let text = state
                .attachment_review
                .as_ref()
                .map_or_else(|| state.composer.text(), |review| review.caption.text());
            if state.ime_preedit {
                return Task::none();
            }
            if let Some(edit) = &state.edit {
                if state.mutation_pending() || text.trim().is_empty() {
                    return Task::none();
                }
                let Some(original) = state.referenceable_message(edit.message_id) else {
                    restore_composer(state);
                    return Task::none();
                };
                if text == original.text {
                    restore_composer(state);
                    state.message_action_error = None;
                    return Task::none();
                }
                let address = MessageAddress {
                    chat_id,
                    message_id: edit.message_id,
                };
                return start_message_mutation(state, address, MessageAction::Edit(text));
            }
            let has_attachments = !state.attachments.is_empty();
            if has_attachments && !state.can_send_selected_attachments()
                || !has_attachments && (!state.open_chat_can_send_text() || text.trim().is_empty())
            {
                return Task::none();
            }
            let count = state.attachments.len().max(1);
            if state.drafts.submissions.len() >= MAX_PENDING_SENDS
                || state.pending_sends.len() + count > MAX_PENDING_SENDS
            {
                state.send_error = Some("Wait for earlier messages to finish sending.".into());
                return Task::none();
            }
            let reply = state.reply_message().map(|original| {
                Box::new(MessageReply {
                    chat_id,
                    message_id: original.id,
                    quote: None,
                    preview: Some(original.reply_preview()),
                })
            });
            let reply_to = reply.as_ref().map(|reply| reply.message_id);
            state.reply_to = None;
            let last_id = state.next_temporary_message_id;
            state.next_temporary_message_id -= count as i64;
            let message_ids: Vec<_> = (state.next_temporary_message_id + 1..=last_id).collect();
            let draft_task = if state.drafts.store.is_some() && !text.is_empty() {
                let task = save_draft_text(state, text.clone());
                if let (Some(id), Some(record)) =
                    (message_ids.first(), state.drafts.active.as_ref())
                {
                    state
                        .drafts
                        .submissions
                        .insert(*id, (chat_id, record.revision));
                }
                task
            } else {
                Task::none()
            };
            state
                .pending_sends
                .extend(message_ids.iter().map(|&id| (id, reply_to)));
            let reload_history = prepare_history_for_send(state);
            let mut outgoing = Vec::with_capacity(count);
            let mut attachments = std::mem::take(&mut state.attachments).into_iter();
            let mut text = if has_attachments && text.trim().is_empty() {
                String::new()
            } else {
                text
            };
            let date = current_unix_timestamp();
            for &message_id in &message_ids {
                let original = attachments.next();
                let photo = original.as_ref().and_then(|file| state.photo_to_send(file));
                let (document, photo_dimensions) = match photo {
                    Some((file, dimensions)) => (Some(file.clone()), Some(*dimensions)),
                    None => (original, None),
                };
                let media = document.as_ref().map(|document| {
                    if let Some((width, height)) = photo_dimensions {
                        return MediaPreview {
                            kind: crate::domain::MediaKind::Photo,
                            width,
                            height,
                            hidden: false,
                            caption_above: false,
                            source: None,
                            video: None,
                            viewer: None,
                            document: None,
                        };
                    }
                    MediaPreview::document(Document {
                        file_id: None,
                        name: document.name().into(),
                        size: None,
                    })
                });
                insert_live_message(
                    state,
                    ChatMessage {
                        id: message_id,
                        date,
                        sender_name: "You".into(),
                        sender_id: None,
                        text: text.clone(),
                        links: Box::default(),
                        text_runs: Box::default(),
                        is_outgoing: true,
                        send_status: crate::domain::SendStatus::Sending,
                        can_reference: false,
                        is_text: media.is_none(),
                        media,
                        media_protected: false,
                        can_save: true,
                        is_edited: false,
                        spoilers_revealed: false,
                        reply: reply.clone(),
                        forwarded_from: None,
                        reactions: Box::default(),
                        is_pinned: false,
                    },
                );
                outgoing.push(OutgoingMessage {
                    local_id: message_id,
                    text: std::mem::take(&mut text),
                    document,
                    photo_dimensions,
                    sticker: None,
                    voice: None,
                });
            }
            state.history_highlight = None;
            state.history_end_revision = state.history_end_revision.wrapping_add(1);
            state.composer = text_editor::Content::new();
            state.attachment_review = None;
            state.composer_has_text = false;
            state.send_error = None;
            let backend = state.backend.clone();
            return Task::batch([
                draft_task,
                Task::perform(
                    async move { backend.send_messages(chat_id, outgoing, reply_to).await },
                    move |result| Message::SendMessageCommandSent {
                        chat_id,
                        message_ids,
                        reload_history,
                        result,
                    },
                ),
            ]);
        }
        Message::SendMessageCommandSent {
            chat_id,
            message_ids,
            reload_history,
            result,
        } => {
            if result.is_err() {
                for &message_id in &message_ids {
                    finish_voice_send(state, chat_id, message_id, false);
                    drop(finish_draft_send(state, chat_id, message_id, false));
                }
            }
            if state.open_chat_id == Some(chat_id) {
                if result.is_err() {
                    for message_id in message_ids {
                        mark_send_failed(
                            state,
                            message_id,
                            crate::domain::SendFailure::WorkerUnavailable,
                        );
                    }
                }
                if reload_history && state.history_loading {
                    return queue_open_history(state, chat_id);
                }
            }
        }
        Message::AuthorizationCommandSent(stage, Err(error))
            if state.authorization_pending == Some(stage) =>
        {
            state.authorization_pending = None;
            state.authorization_error = Some(error.to_string());
        }
        Message::AuthorizationCommandSent(..) => {}
    }
    Task::none()
}

fn prepare_history_for_send(state: &mut State) -> bool {
    let reload_history = state.has_newer_messages;
    if reload_history {
        let selected = history_pin_ids(state);
        state.history_pins.retain(|pin| selected.contains(&pin.id));
        for message in std::mem::take(&mut state.messages) {
            if state.pending_sends.contains_key(&message.id) {
                state.messages.push(message);
            } else if selected.contains(&message.id) {
                state.history_pins.push(message);
            }
        }
        state.history_loading = true;
        state.history_error = None;
        state.has_older_messages = false;
        state.has_newer_messages = false;
        state.history_request = None;
        state.history_failed = None;
    }
    state.history_viewport = None;
    reload_history
}

fn cancel_voice(state: &mut State) -> Option<VoiceWorkerDone> {
    let phase = state.voice.take()?.phase;
    match phase {
        VoicePhase::Recording { done, .. } | VoicePhase::Preview { done, .. } => Some(done),
        VoicePhase::Ready(_) | VoicePhase::Sending { .. } => None,
    }
}

fn finish_voice_send(state: &mut State, chat_id: i64, id: i64, sent: bool) {
    if let Some(session) = &mut state.voice
        && session.chat_id == chat_id
        && let VoicePhase::Sending { clip, id: sending } = &session.phase
        && *sending == id
    {
        if sent {
            state.voice = None;
        } else {
            session.phase = VoicePhase::Ready(clip.clone());
            state.send_error =
                Some("Telegram couldn't send the voice message. You can retry.".into());
        }
    }
}

fn send_composer_media(state: &mut State, chat_id: i64, media: ComposerMedia) -> Task<Message> {
    let id = state.next_temporary_message_id;
    state.next_temporary_message_id -= 1;
    let reply = state.reply_message().map(|original| {
        Box::new(MessageReply {
            chat_id,
            message_id: original.id,
            quote: None,
            preview: Some(original.reply_preview()),
        })
    });
    let reply_to = reply.as_ref().map(|reply| reply.message_id);
    state.reply_to = None;
    state.pending_sends.insert(id, reply_to);
    let reload_history = prepare_history_for_send(state);
    let (sticker, voice, kind, width, height, source) = match media {
        ComposerMedia::Sticker(sticker) => {
            let width = sticker.width.max(1) as u32;
            let height = sticker.height.max(1) as u32;
            let source = sticker.preview.clone();
            (
                Some(sticker),
                None,
                crate::domain::MediaKind::Sticker,
                width,
                height,
                source,
            )
        }
        ComposerMedia::Voice(voice) => {
            let duration_seconds = voice.seconds;
            (
                None,
                Some(voice),
                crate::domain::MediaKind::Voice { duration_seconds },
                1,
                1,
                None,
            )
        }
    };
    insert_live_message(
        state,
        ChatMessage {
            id,
            date: current_unix_timestamp(),
            sender_name: "You".into(),
            sender_id: None,
            text: String::new(),
            text_runs: Box::default(),
            links: Box::default(),
            is_outgoing: true,
            send_status: crate::domain::SendStatus::Sending,
            can_reference: false,
            is_text: false,
            media: Some(MediaPreview {
                kind,
                width,
                height,
                hidden: false,
                caption_above: false,
                source,
                video: None,
                viewer: None,
                document: None,
            }),
            media_protected: false,
            can_save: true,
            is_edited: false,
            spoilers_revealed: false,
            reply,
            forwarded_from: None,
            reactions: Box::default(),
            is_pinned: false,
        },
    );
    state.send_error = None;
    state.history_highlight = None;
    state.history_end_revision = state.history_end_revision.wrapping_add(1);
    let backend = state.backend.clone();
    Task::perform(
        async move {
            backend
                .send_messages(
                    chat_id,
                    vec![OutgoingMessage {
                        local_id: id,
                        text: String::new(),
                        document: None,
                        photo_dimensions: None,
                        sticker,
                        voice,
                    }],
                    reply_to,
                )
                .await
        },
        move |result| Message::SendMessageCommandSent {
            chat_id,
            message_ids: vec![id],
            reload_history,
            result,
        },
    )
}

fn clear_attachments(state: &mut State) {
    state.attachments.clear();
    state.attachment_review = None;
    state.attachment_preview_request = None;
    state.clipboard_paste = None;
    if state.attachment_picker != AttachmentPicker::Closed {
        state.attachment_picker = AttachmentPicker::DiscardResult;
    }
}

fn add_attachments(
    state: &mut State,
    attachments: impl IntoIterator<Item = LocalAttachment>,
) -> Task<Message> {
    let mut added = Vec::<LocalAttachment>::new();
    for file in attachments {
        if !state
            .attachments
            .iter()
            .chain(&added)
            .any(|existing| existing.path() == file.path())
        {
            added.push(file);
        }
    }
    if state.attachments.len() + added.len() > MAX_ATTACHMENTS {
        state.send_error = Some(AttachmentPickerError::TooManyFiles.to_string());
        return focus_conversation(state);
    }
    let images: Vec<_> = added
        .iter()
        .filter(|file| is_image_attachment(file))
        .cloned()
        .collect();
    state.attachments.extend(added);
    state.send_error = None;
    if images.is_empty() {
        return focus_conversation(state);
    }
    let request_id = state.action_request_id();
    let (cancel_on_drop, cancelled) = watch::channel(());
    state.attachment_preview_request = Some((request_id, cancel_on_drop));
    let prepare_photos = state.send_permissions.photos;
    Task::perform(
        prepare_attachment_pictures(images, prepare_photos, cancelled),
        move |pictures| Message::AttachmentPreviews {
            request_id,
            pictures,
        },
    )
}

fn is_image_attachment(file: &LocalAttachment) -> bool {
    Path::new(file.path())
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["png", "jpg", "jpeg", "webp"]
                .iter()
                .any(|supported| ext.eq_ignore_ascii_case(supported))
        })
}

async fn prepare_attachment_pictures(
    files: Vec<LocalAttachment>,
    prepare_photos: bool,
    cancelled: watch::Receiver<()>,
) -> HashMap<String, AttachmentPicture> {
    static DECODER: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let Ok(_permit) = DECODER.acquire().await else {
        return HashMap::new();
    };
    if cancelled.has_changed().is_err() {
        return HashMap::new();
    }
    let (finished, wait) = iced::futures::channel::oneshot::channel();
    if std::thread::Builder::new()
        .name("attachment-preview".into())
        .spawn(move || {
            let pictures = files
                .into_iter()
                .take_while(|_| cancelled.has_changed().is_ok())
                .filter_map(|file| {
                    prepare_attachment_picture(&file, prepare_photos)
                        .map(|picture| (file.path().into(), picture))
                })
                .collect();
            let _ = finished.send(pictures);
        })
        .is_err()
    {
        return HashMap::new();
    }
    wait.await.unwrap_or_default()
}

fn prepare_attachment_picture(
    file: &LocalAttachment,
    prepare_photos: bool,
) -> Option<AttachmentPicture> {
    use ::image::ImageDecoder as _;

    const MAX_INPUT: u64 = 32 * 1024 * 1024;
    let path = Path::new(file.path());
    if !path
        .metadata()
        .ok()
        .is_some_and(|metadata| metadata.is_file() && metadata.len() <= MAX_INPUT)
    {
        return None;
    }
    let mut reader = ::image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = ::image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().ok()?;
    limits.reserve(decoder.total_bytes()).ok()?;
    decoder.set_limits(limits).ok()?;
    let orientation = decoder.orientation().ok();
    let mut decoded = ::image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(orientation) = orientation {
        decoded.apply_orientation(orientation);
    }
    let preview = if decoded.width().max(decoded.height()) > 512 {
        decoded.thumbnail(512, 512).into_rgba8()
    } else {
        decoded.to_rgba8()
    };
    let (width, height) = preview.dimensions();
    let thumbnail = image::Handle::from_rgba(width, height, preview.into_raw());
    let photo = prepare_photos.then(|| prepare_jpeg(decoded)).flatten();
    Some(AttachmentPicture { thumbnail, photo })
}

#[cfg(target_os = "linux")]
fn prepare_jpeg(decoded: ::image::DynamicImage) -> Option<(LocalAttachment, (u32, u32))> {
    let (width, height) = (decoded.width(), decoded.height());
    if width.max(height) > width.min(height).saturating_mul(20) {
        return None;
    }
    let decoded = if width.max(height) > 1600 {
        decoded.thumbnail(1600, 1600)
    } else {
        decoded
    };
    let rgba = decoded.into_rgba8();
    let dimensions = rgba.dimensions();
    let rgb =
        ::image::RgbImage::from_fn(dimensions.0, dimensions.1, |x, y| {
            let [r, g, b, alpha] = rgba.get_pixel(x, y).0;
            let alpha = u16::from(alpha);
            ::image::Rgb([r, g, b].map(|channel| {
                ((u16::from(channel) * alpha + 255 * (255 - alpha) + 127) / 255) as u8
            }))
        });
    let mut bytes = Vec::new();
    ::image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 88)
        .encode_image(&rgb)
        .ok()?;
    Some((LocalAttachment::stage_jpeg(&bytes).ok()?, dimensions))
}

#[cfg(not(target_os = "linux"))]
fn prepare_jpeg(_: ::image::DynamicImage) -> Option<(LocalAttachment, (u32, u32))> {
    None
}

async fn choose_attachments() -> Result<Vec<String>, AttachmentPickerError> {
    let (finished, wait) = iced::futures::channel::oneshot::channel();
    std::thread::Builder::new()
        .name("attachment-picker".into())
        .spawn(move || {
            let _ = finished.send(run_attachment_picker());
        })
        .map_err(|_| AttachmentPickerError::Unavailable)?;
    wait.await.map_err(|_| AttachmentPickerError::Unavailable)?
}

fn run_attachment_picker() -> Result<Vec<String>, AttachmentPickerError> {
    use std::{
        hash::{BuildHasher, RandomState},
        io::ErrorKind,
        process::{Command, Stdio},
    };

    // Each dialog uses a fresh separator so ordinary path characters remain valid.
    let separator = format!("{}-ticed-file-selection", RandomState::new().hash_one(()));
    let output = Command::new("zenity")
        .args([
            "--file-selection",
            "--multiple",
            "--title=Attach files",
            "--separator",
            &separator,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|error| match error.kind() {
            ErrorKind::NotFound => AttachmentPickerError::MissingProgram,
            _ => AttachmentPickerError::Unavailable,
        })?;
    match output.status.code() {
        Some(0) => parse_attachment_paths(&output.stdout, &separator),
        Some(1) => Ok(Vec::new()),
        _ => Err(AttachmentPickerError::Unavailable),
    }
}

fn parse_attachment_paths(
    output: &[u8],
    separator: &str,
) -> Result<Vec<String>, AttachmentPickerError> {
    let output = std::str::from_utf8(output).map_err(|_| AttachmentPickerError::InvalidFile)?;
    let output = output.strip_suffix('\n').unwrap_or(output);
    let paths = output.split(separator);
    if paths.clone().take(MAX_ATTACHMENTS + 1).count() > MAX_ATTACHMENTS {
        return Err(AttachmentPickerError::TooManyFiles);
    }
    paths
        .map(|path| {
            validate_attachment_path(path)?;
            Ok(path.to_owned())
        })
        .collect()
}

fn validate_attachment_path(path: &str) -> Result<(), AttachmentPickerError> {
    let local = Path::new(path);
    if !local.is_absolute() || !local.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return Err(AttachmentPickerError::InvalidFile);
    }
    Ok(())
}

async fn read_clipboard_attachments() -> Result<Vec<LocalAttachment>, AttachmentPickerError> {
    use std::sync::atomic::{AtomicBool, Ordering};

    static READING: AtomicBool = AtomicBool::new(false);
    if READING.swap(true, Ordering::AcqRel) {
        return Ok(Vec::new());
    }
    let (finished, wait) = iced::futures::channel::oneshot::channel();
    let worker = std::thread::Builder::new()
        .name("clipboard-attachments".into())
        .spawn(move || {
            let result = read_clipboard_selection();
            READING.store(false, Ordering::Release);
            let _ = finished.send(result);
        });
    if worker.is_err() {
        READING.store(false, Ordering::Release);
        return Ok(Vec::new());
    }
    wait.await.unwrap_or_else(|_| Ok(Vec::new()))
}

fn read_clipboard_selection() -> Result<Vec<LocalAttachment>, AttachmentPickerError> {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    read_attachment_formats(|mime| clipboard_output(wayland, mime))
}

fn read_attachment_formats(
    mut read: impl FnMut(Option<&str>) -> Result<Option<Vec<u8>>, AttachmentPickerError>,
) -> Result<Vec<LocalAttachment>, AttachmentPickerError> {
    const FILE_LIST_TYPES: [&str; 2] = ["x-special/gnome-copied-files", "text/uri-list"];
    let Some(types) = read(None)? else {
        return Ok(Vec::new());
    };
    let types = String::from_utf8_lossy(&types);
    let offered = |mime| types.lines().any(|line| line.trim() == mime);
    for mime in FILE_LIST_TYPES.into_iter().filter(|mime| offered(*mime)) {
        if let Some(selection) = read(Some(mime))? {
            let paths = parse_clipboard_file_list(&selection)?;
            if !paths.is_empty() {
                return Ok(paths.into_iter().map(LocalAttachment::from).collect());
            }
        }
    }
    #[cfg(target_os = "linux")]
    if offered("image/png") {
        let bytes = read(Some("image/png"))?.ok_or(AttachmentPickerError::InvalidImage)?;
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.get(12..16) != Some(b"IHDR") {
            return Err(AttachmentPickerError::InvalidImage);
        }
        let image = LocalAttachment::stage_png(&bytes).map_err(|error| match error.kind() {
            std::io::ErrorKind::WouldBlock => AttachmentPickerError::TooManyImages,
            _ => AttachmentPickerError::ImageUnavailable,
        })?;
        return Ok(vec![image]);
    }
    Ok(Vec::new())
}

fn clipboard_output(
    wayland: bool,
    mime: Option<&str>,
) -> Result<Option<Vec<u8>>, AttachmentPickerError> {
    use std::{
        io::Read,
        process::{Command, Stdio},
    };

    let is_png = mime == Some("image/png");
    let output_limit = if is_png { 16 * 1024 * 1024 } else { 128 * 1024 };
    // The clipboard owner can stall or supply an arbitrarily large payload.
    let mut command = Command::new("timeout");
    command.args(["--kill-after=0.1s", if is_png { "2s" } else { "0.3s" }]);
    if wayland {
        command.args(["wl-paste", "--no-newline"]);
        if let Some(mime) = mime {
            command.args(["--type", mime]);
        } else {
            command.arg("--list-types");
        }
    } else {
        command.args([
            "xclip",
            "-selection",
            "clipboard",
            "-out",
            "-target",
            mime.unwrap_or("TARGETS"),
        ]);
    }
    let Ok(mut child) = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    let read_ok = child.stdout.take().is_some_and(|stdout| {
        stdout
            .take(output_limit + 1)
            .read_to_end(&mut bytes)
            .is_ok()
    });
    let success = child.wait().is_ok_and(|status| status.success());
    if bytes.len() as u64 > output_limit {
        return Err(if is_png {
            AttachmentPickerError::ImageTooLarge
        } else {
            AttachmentPickerError::TooManyFiles
        });
    }
    Ok((read_ok && success).then_some(bytes))
}

fn parse_clipboard_file_list(output: &[u8]) -> Result<Vec<String>, AttachmentPickerError> {
    let output = std::str::from_utf8(output).map_err(|_| AttachmentPickerError::InvalidFile)?;
    let mut files = Vec::new();
    // URI lists may have comments or non-file URLs, and GNOME adds a copy/cut line.
    for line in output.lines() {
        let Some((scheme, rest)) = line.split_once(':') else {
            continue;
        };
        if !scheme.eq_ignore_ascii_case("file") {
            continue;
        }
        let uri_path = if let Some(authority_and_path) = rest.strip_prefix("//") {
            let Some(slash) = authority_and_path.find('/') else {
                continue;
            };
            let authority = &authority_and_path[..slash];
            if !(authority.is_empty() || authority.eq_ignore_ascii_case("localhost")) {
                continue;
            }
            &authority_and_path[slash..]
        } else {
            rest
        };
        let path = decode_clipboard_file_path(uri_path)?;
        if !files.contains(&path) {
            if files.len() == MAX_ATTACHMENTS {
                return Err(AttachmentPickerError::TooManyFiles);
            }
            validate_attachment_path(&path)?;
            files.push(path);
        }
    }
    Ok(files)
}

fn decode_clipboard_file_path(uri_path: &str) -> Result<String, AttachmentPickerError> {
    let mut decoded = Vec::with_capacity(uri_path.len());
    let mut bytes = uri_path.bytes();
    let read_hex = |byte: Option<u8>| {
        byte.and_then(|byte| char::from(byte).to_digit(16))
            .map(|digit| digit as u8)
            .ok_or(AttachmentPickerError::InvalidFile)
    };
    while let Some(byte) = bytes.next() {
        let byte = match byte {
            b'%' => read_hex(bytes.next())? * 16 + read_hex(bytes.next())?,
            b'?' | b'#' => return Err(AttachmentPickerError::InvalidFile),
            _ => byte,
        };
        decoded.push(byte);
    }
    String::from_utf8(decoded).map_err(|_| AttachmentPickerError::InvalidFile)
}

fn should_notify(
    incoming: bool,
    muted: bool,
    address: MessageAddress,
    last_read_message_id: i64,
    focused: bool,
    open_chat_id: Option<i64>,
) -> bool {
    incoming
        && !muted
        && address.message_id > last_read_message_id
        && (!focused || open_chat_id != Some(address.chat_id))
}

async fn deliver_notification(title: String) {
    run_desktop_command(
        "notify-send",
        [
            "--app-name=Ticed".into(),
            "--".into(),
            title,
            "New message".into(),
        ],
    )
    .await;
}

async fn run_desktop_command<const N: usize>(program: &'static str, args: [String; N]) -> bool {
    let (finished, wait) = iced::futures::channel::oneshot::channel();
    let worker = std::thread::Builder::new()
        .name("desktop-command".into())
        .spawn(move || {
            use std::process::{Command, Stdio};

            let success = Command::new(program)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            let _ = finished.send(success);
        });
    worker.is_ok() && wait.await.unwrap_or(false)
}

fn open_link(state: &mut State, target: ChatLink) -> Task<Message> {
    state.link_error = None;
    match target {
        ChatLink::Web(url) => {
            if state.web_link_pending {
                return Task::none();
            }
            if !cfg!(target_os = "linux") {
                state.link_error =
                    Some("Opening links in the default browser is unavailable on this platform.");
                return Task::none();
            }
            state.web_link_pending = true;
            Task::perform(
                run_desktop_command("xdg-open", [url.into()]),
                Message::WebLinkFinished,
            )
        }
        ChatLink::Telegram(url) => {
            let request_id = state.action_request_id();
            let (cancel, cancellation) = watch::channel(());
            state.link_pending = Some((request_id, cancel));
            let backend = state.backend.clone();
            Task::perform(
                async move { backend.resolve_link(request_id, url, cancellation).await },
                move |result| Message::LinkQueued { request_id, result },
            )
        }
    }
}

fn finish_link(state: &mut State, request_id: u64) -> bool {
    state
        .link_pending
        .take_if(|(active, _)| *active == request_id)
        .is_some()
}

fn update_mute_deadline(state: &mut State) -> Task<Message> {
    let now = i64::from(current_unix_timestamp());
    let next = state
        .chats
        .iter()
        .chain(state.open_chat_summary.iter())
        .filter_map(|chat| state.effective_mute(chat).and_then(MuteUntil::deadline))
        .filter(|&deadline| deadline > now)
        .min();
    if next == state.mute_deadline.as_ref().map(|(deadline, _)| *deadline) {
        return Task::none();
    }
    state.mute_deadline = None;
    if let Some(deadline) = next {
        let (cancel, receiver) = watch::channel(());
        state.mute_deadline = Some((deadline, cancel));
        let backend = state.backend.clone();
        return Task::perform(
            async move { backend.schedule_mute_deadline(deadline, receiver).await },
            |_| Message::DraftCommandQueued,
        );
    }
    Task::none()
}

fn start_chat_action(state: &mut State, menu: ChatMenu, action: ChatAction) -> Task<Message> {
    if state.chat_action.is_some() || state.chat_list != menu.list {
        return Task::none();
    }
    state.chat_menu = None;
    state.chat_action_error = None;
    let chat_id = menu.chat_id;
    let request_id = state.action_request_id();
    state.chat_action = Some((chat_id, request_id));
    let backend = state.backend.clone();
    Task::perform(
        async move { backend.chat_action(chat_id, request_id, action).await },
        move |result| {
            if result.is_err() {
                Message::ChatActionUnavailable {
                    chat_id,
                    request_id,
                }
            } else {
                Message::DraftCommandQueued
            }
        },
    )
}

fn sort_chats(chats: &mut [ChatSummary]) {
    chats.sort_unstable_by_key(|chat| std::cmp::Reverse((chat.position, chat.id)));
}

fn add_live_chat(state: &mut State, chat: ChatSummary) {
    let limit = state
        .chat_pages
        .next_offset
        .saturating_sub(state.chat_pages.first_offset);
    if !state.chat_pages.finished
        && !state
            .chats
            .iter()
            .take(limit)
            .next_back()
            .is_some_and(|last| (chat.position, chat.id) > (last.position, last.id))
    {
        return;
    }
    if state.chat_pages.first_offset > 0
        && state
            .chats
            .first()
            .is_some_and(|first| (chat.position, chat.id) > (first.position, first.id))
    {
        state.chat_pages.first_offset += 1;
        state.chat_pages.next_offset += 1;
        return;
    }
    state.chats.push(chat);
    sort_chats(&mut state.chats);
    if state.chat_pages.finished {
        state.chat_pages.next_offset += 1;
        trim_chats(state, ChatPageKind::Previous);
    } else {
        state.chats.truncate(limit.min(CHAT_CACHE_LIMIT));
    }
}

fn update_chat_summary(existing: &mut ChatSummary, mut incoming: ChatSummary) {
    // A snapshot can overtake a queued inbox or outbox update.
    if incoming.last_read_inbox_message_id < existing.last_read_inbox_message_id {
        incoming.last_read_inbox_message_id = existing.last_read_inbox_message_id;
        incoming.unread_count = existing.unread_count;
    }
    if let (Some(read), Some(previous)) = (
        &mut incoming.last_read_outbox_message_id,
        existing.last_read_outbox_message_id,
    ) {
        *read = (*read).max(previous);
    }
    *existing = incoming;
}

fn update_pinned_chat(state: &mut State, incoming: &ChatSummary) {
    for selected in state
        .open_chat_summary
        .iter_mut()
        .chain(&mut state.forward_chat_summary)
    {
        if selected.id == incoming.id {
            update_chat_summary(selected, incoming.clone());
        }
    }
}

fn trim_chats(state: &mut State, arrival: ChatPageKind) {
    let excess = state.chats.len().saturating_sub(CHAT_CACHE_LIMIT);
    if excess == 0 {
        return;
    }
    if arrival == ChatPageKind::Next {
        state.chats.drain(..excess);
        state.chat_pages.first_offset += excess;
    } else {
        state.chats.truncate(CHAT_CACHE_LIMIT);
        state.chat_pages.next_offset = state.chat_pages.next_offset.saturating_sub(excess);
        state.chat_pages.after = state.chats.last().map(|chat| chat.id);
        state.chat_pages.finished = false;
    }
}

fn restore_chat_scroll(state: &State, viewport: Option<ChatListViewport>) -> Task<Message> {
    let Some(viewport) = viewport else {
        return Task::none();
    };
    let Some(index) = state
        .chats
        .iter()
        .position(|chat| Some(chat.id) == viewport.anchor)
    else {
        return Task::none();
    };
    iced::widget::operation::scroll_to(
        CHAT_LIST_SCROLL_ID,
        iced::widget::operation::AbsoluteOffset {
            x: 0.0,
            y: index as f32 * viewport.row_height + viewport.inset,
        },
    )
}

fn switch_chat_list(state: &mut State, list: ChatList) -> Task<Message> {
    state.chat_menu = None;
    if state.chat_list == list {
        return Task::none();
    }
    state.open_chat_summary = state.open_chat_id.and_then(|id| state.chat(id)).cloned();
    state.chat_list = list;
    state.chats.clear();
    state.chat_pages = ChatPages::default();
    state.avatars.reset();
    Task::batch([
        iced::widget::operation::snap_to(
            CHAT_LIST_SCROLL_ID,
            iced::widget::scrollable::RelativeOffset::START,
        ),
        request_next_chat_page(state),
    ])
}

fn request_next_chat_page(state: &mut State) -> Task<Message> {
    if state.chat_pages.finished {
        return Task::none();
    }
    request_chat_page(
        state,
        state.chat_pages.next_offset,
        CHAT_PAGE_SIZE,
        state
            .chat_pages
            .after
            .or_else(|| state.chats.last().map(|chat| chat.id))
            .map(ChatPageAnchor::After),
        ChatPageKind::Next,
    )
}

fn request_previous_chat_page(state: &mut State) -> Task<Message> {
    let offset = state.chat_pages.first_offset;
    if offset == 0 {
        return Task::none();
    }
    request_chat_page(
        state,
        offset.saturating_sub(CHAT_PAGE_SIZE),
        offset.min(CHAT_PAGE_SIZE),
        state
            .chats
            .first()
            .map(|chat| ChatPageAnchor::Before(chat.id)),
        ChatPageKind::Previous,
    )
}

fn refresh_pending_chat_pages(state: &mut State) -> Task<Message> {
    if state.chat_pages.refresh_required {
        refresh_chat_pages(state)
    } else {
        Task::none()
    }
}

fn refresh_chat_pages(state: &mut State) -> Task<Message> {
    if state.chat_pages.pending.is_some() {
        return Task::none();
    }
    let offset = state.chat_pages.first_offset;
    let count = state
        .chat_pages
        .next_offset
        .saturating_sub(offset)
        .min(CHAT_CACHE_LIMIT);
    state.chat_pages.refresh_required = false;
    if count == 0 {
        return Task::none();
    }
    request_chat_page(state, offset, count, None, ChatPageKind::Refresh)
}

fn request_chat_page(
    state: &mut State,
    offset: usize,
    limit: usize,
    anchor: Option<ChatPageAnchor>,
    kind: ChatPageKind,
) -> Task<Message> {
    if state.chat_pages.pending.is_some()
        || state.logout_pending
        || state.authorization_state != Some(AuthorizationState::Ready)
        || state.logout_pending
    {
        return Task::none();
    }
    let request_id = state.action_request_id();
    let query = ChatPageQuery {
        list: state.chat_list,
        request_id,
        offset,
        limit,
        anchor,
        load_missing: kind == ChatPageKind::Next,
    };
    state.chat_pages.started = true;
    state.chat_pages.pending = Some((query, kind));
    state.chat_pages.error = None;
    let backend = state.backend.clone();
    Task::perform(
        async move { backend.load_chat_page(query).await },
        move |result| Message::ChatPageQueued { request_id, result },
    )
}

fn retry_chat_page(state: &mut State) -> Task<Message> {
    match state.chat_pages.retry {
        Some(ChatPageKind::Previous) => request_previous_chat_page(state),
        Some(ChatPageKind::Refresh) => refresh_chat_pages(state),
        _ => request_next_chat_page(state),
    }
}

fn fail_chat_page(state: &mut State, request_id: u64, message: String) -> Task<Message> {
    if let Some((_, kind)) = state
        .chat_pages
        .pending
        .filter(|(query, _)| query.request_id == request_id)
    {
        state.chat_pages.pending = None;
        state.chat_pages.retry = Some(kind);
        state.chat_pages.error = Some(message);
        if std::mem::take(&mut state.chat_pages.retry_on_failure) {
            return retry_chat_page(state);
        }
    }
    Task::none()
}

fn draft_key(state: &State, chat_id: i64) -> Option<(i64, i64)> {
    Some((state.drafts.account?, chat_id))
}

fn begin_draft_read(state: &mut State) -> Task<Message> {
    let Some(chat_id) = state.open_chat_id else {
        return Task::none();
    };
    let Some(key) = draft_key(state, chat_id) else {
        return Task::none();
    };
    let Some(store) = state.drafts.store.as_ref() else {
        return Task::none();
    };
    let read = store.read(key);
    let request = state.action_request_id();
    state.drafts.read_request = Some(request);
    state.drafts.local_loading = true;
    let backend = state.backend.clone();
    Task::batch([
        Task::perform(
            async move { read.await.ok().and_then(Result::ok).ok_or(()) },
            move |result| Message::DraftRead(request, result),
        ),
        Task::perform(
            async move { backend.read_draft(chat_id, request).await },
            |_| Message::DraftCommandQueued,
        ),
    ])
}

fn set_draft_text(state: &mut State, text: &str) {
    let content = text_editor::Content::with_text(text);
    if let Some(edit) = &mut state.edit {
        edit.draft = content;
    } else {
        state.composer = content;
        state.refresh_composer_has_text();
    }
}

fn apply_remote_draft(state: &mut State) {
    if state.drafts.local_loading {
        return;
    }
    let Some(Some(remote)) = state.drafts.remote.take() else {
        return;
    };
    let revision = remote.date.max(0) as u64 * 1000;
    if state
        .drafts
        .active
        .as_ref()
        .is_some_and(|active| active.dirty || active.revision / 1000 >= revision / 1000)
    {
        return;
    }
    state.drafts.revision = state.drafts.revision.max(revision);
    set_draft_text(state, &remote.text);
    let record = drafts::Record {
        text: remote.text,
        dirty: false,
        revision,
    };
    if let (Some(key), Some(store)) = (
        state.open_chat_id.and_then(|chat| draft_key(state, chat)),
        &state.drafts.store,
    ) {
        drop(store.write(key, record.clone()));
    }
    state.drafts.active = Some(record);
}

fn draft_revision(state: &mut State) -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis() as u64);
    state.drafts.revision = millis.max(state.drafts.revision.saturating_add(1));
    state.drafts.revision
}

fn save_composer_draft(state: &mut State) -> Task<Message> {
    if state.edit.is_some() {
        return Task::none();
    }
    save_draft_text(state, state.composer.text())
}

fn save_draft_text(state: &mut State, text: String) -> Task<Message> {
    let Some(chat_id) = state.open_chat_id else {
        return Task::none();
    };
    if state.drafts.store.is_none() {
        return Task::none();
    }
    state.drafts.recovery = false;
    if state
        .drafts
        .active
        .as_ref()
        .is_some_and(|active| active.text == text)
    {
        return Task::none();
    }
    let revision = draft_revision(state);
    let record = drafts::Record {
        text,
        dirty: true,
        revision,
    };
    state.drafts.active = Some(record.clone());
    if let (Some(key), Some(store)) = (draft_key(state, chat_id), &state.drafts.store) {
        let write = store.write(key, record);
        return Task::perform(
            async move { write.await.is_ok_and(|result| result.is_ok()) },
            move |saved| Message::DraftStored(chat_id, revision, saved),
        );
    }
    Task::none()
}

fn sync_active_draft(state: &State) -> Task<Message> {
    if let (Some(chat_id), Some(record)) = (state.open_chat_id, &state.drafts.active)
        && record.dirty
        && state.drafts.account.is_some()
    {
        return sync_draft(state, chat_id, record.clone());
    }
    Task::none()
}

fn sync_draft(state: &State, chat_id: i64, record: drafts::Record) -> Task<Message> {
    if state.connection_state != Some(ConnectionState::Online) {
        return Task::none();
    }
    let backend = state.backend.clone();
    Task::perform(
        async move {
            backend
                .sync_draft(chat_id, record.revision, record.text)
                .await
        },
        |_| Message::DraftCommandQueued,
    )
}

fn finish_draft_send(state: &mut State, chat_id: i64, id: i64, sent: bool) -> Task<Message> {
    let Some((_, revision)) = state
        .drafts
        .submissions
        .remove(&id)
        .filter(|(chat, _)| *chat == chat_id)
    else {
        return Task::none();
    };
    if !sent {
        if state.open_chat_id == Some(chat_id)
            && state
                .drafts
                .active
                .as_ref()
                .is_some_and(|draft| draft.revision == revision)
        {
            state.drafts.recovery = true;
        }
        return Task::none();
    }
    if let Some(key) = draft_key(state, chat_id) {
        let new_revision = draft_revision(state);
        if let Some(store) = &state.drafts.store {
            let record = drafts::Record {
                dirty: true,
                revision: new_revision,
                text: String::new(),
            };
            let replace = store.replace(key, revision, record.clone());
            return Task::perform(
                async move { replace.await.is_ok_and(|result| matches!(result, Ok(true))) },
                move |cleared| Message::DraftCleared {
                    chat_id,
                    revision,
                    record,
                    cleared,
                },
            );
        }
    }
    Task::none()
}

fn open_conversation(state: &mut State, chat_id: i64, message_id: Option<i64>) -> Task<Message> {
    state.message_menu = None;
    state.chat_menu = None;
    state.reaction_menu = None;
    state.link_pending = None;
    state.link_error = None;
    let switched = state.open_chat_id != Some(chat_id);
    let outgoing_draft = if switched {
        sync_active_draft(state)
    } else {
        Task::none()
    };
    if switched {
        state.pinned = PinnedMessages::default();
        state.peer_panel = None;
        state.peer_image.reset();
        drop(cancel_voice(state));
        state.drafts.active = None;
        state.drafts.remote = None;
        state.drafts.read_request = None;
        state.drafts.recovery = false;
        state.drafts.error = false;
        state.drafts.local_loading = false;
        state.reaction_error = None;
        tracing::debug!(target: "tg_desktop_rs::perf", event = "switch_applied");
        state.open_chat_summary = state.chat(chat_id).cloned();
        state.open_chat_id = Some(chat_id);
        state.history_highlight = None;
        state.unread_snapshot = state
            .open_chat_summary
            .as_ref()
            .filter(|chat| chat.unread_count > 0 && chat.last_read_inbox_message_id > 0)
            .map(|chat| chat.last_read_inbox_message_id);
        state.jump_to_latest = false;
        state.retry_history_on_failure = false;
        state.send_permissions = SendPermissions::default();
        state.text_permission_known = false;
        state.emoji_picker = None;
        state.sticker_picker = None;
        state.sticker_media.reset();
        state.ime_preedit = false;
        state.history_read = HistoryRead::default();
        state.edit = None;
        state.delete_confirmation = None;
        state.message_action_error = None;
        state.reply_to = None;
        state.forward_selection = None;
        state.forward_chat_summary = None;
        state.forward_status = None;
        state.messages.clear();
        state.document_result = None;
        state.media.reset();
        state.video.select(None);
        close_media_view(state);
        state.history_pins.clear();
        state.pending_sends.clear();
        clear_attachments(state);
        state.has_older_messages = false;
        state.has_newer_messages = false;
        state.history_request = None;
        state.history_failed = None;
        state.history_viewport = None;
        state.composer = text_editor::Content::new();
        state.composer_has_text = false;
        state.send_error = None;
    }
    if !switched
        && message_id.is_none()
        && (state.history_error.is_none() || !state.messages.is_empty())
        && state.history_location.is_none()
        && !state.has_newer_messages
    {
        return Task::none();
    }
    state.history_request = None;
    state.history_failed = None;
    state.history_highlight = None;
    state.history_location = message_id.map(|message_id| HistoryLocation {
        address: MessageAddress {
            chat_id,
            message_id,
        },
        request_id: 0,
    });
    state.history_loading = true;
    state.history_error = None;
    if message_id.is_some() {
        close_media_view(state);
    }
    let incoming_draft = if switched {
        begin_draft_read(state)
    } else {
        Task::none()
    };
    let history = queue_open_history(state, chat_id);
    Task::batch([outgoing_draft, incoming_draft, history])
}

fn request_search(state: &mut State, more: bool) -> Task<Message> {
    let request_id = state.action_request_id();
    let Some(search) = &mut state.search else {
        return Task::none();
    };
    if search.loading() || search.query.trim().is_empty() {
        return Task::none();
    }
    let cursor = search.page.as_ref().and_then(|page| page.next.clone());
    if more && cursor.is_none() {
        return Task::none();
    }
    let request = SearchRequest {
        id: request_id,
        scope: search.scope,
        query: search.query.trim().into(),
        cursor: if more { cursor } else { None },
    };
    let (cancel, cancellation) = watch::channel(());
    search.pending = Some((request_id, cancel));
    search.error = None;
    let backend = state.backend.clone();
    Task::perform(
        async move { backend.search(request, cancellation).await },
        move |result| Message::SearchQueued { request_id, result },
    )
}

fn finish_search(
    state: &mut State,
    request_id: u64,
    result: Result<SearchPage, &'static str>,
) -> bool {
    if let Some(search) = &mut state.search
        && search
            .pending
            .take_if(|(active, _)| *active == request_id)
            .is_some()
    {
        match result {
            Ok(page) => {
                search.page = Some(page);
                return true;
            }
            Err(error) => search.error = Some(error),
        }
    }
    false
}

fn queue_open_history(state: &mut State, chat_id: i64) -> Task<Message> {
    let backend = state.backend.clone();
    let request_id = state.action_request_id();
    state.history_open_request = Some(request_id);
    state.pinned.banner_request = Some(request_id);
    if let Some(location) = &mut state.history_location {
        location.request_id = request_id;
    }
    let location = state.history_location;
    Task::perform(
        async move { backend.open_chat(chat_id, request_id, location).await },
        move |result| Message::ChatOpenCommandSent {
            chat_id,
            request_id,
            result,
        },
    )
}

fn retry_open_history(state: &mut State) -> Task<Message> {
    if state.history_error.is_none()
        || state.history_loading
        || state.history_request.is_some()
        || state.logout_pending
    {
        return Task::none();
    }
    if let Some(edge) = state.history_failed {
        let Some(mut viewport) = state
            .history_viewport
            .filter(|viewport| viewport.near(edge))
        else {
            return Task::none();
        };
        viewport.direction = Some(match edge {
            HistoryEdge::Older => HistoryScrollDirection::Up,
            HistoryEdge::Newer => HistoryScrollDirection::Down,
        });
        return request_history_page(state, viewport, edge);
    }
    if let Some(chat_id) = state.open_chat_id {
        state.history_loading = true;
        state.history_error = None;
        return queue_open_history(state, chat_id);
    }
    Task::none()
}

fn request_history_page(
    state: &mut State,
    viewport: HistoryViewport,
    edge: HistoryEdge,
) -> Task<Message> {
    if state.history_request.is_some()
        || state.history_loading
        || state.logout_pending
        || (state.history_failed == Some(edge)
            && viewport.direction
                != Some(match edge {
                    HistoryEdge::Older => HistoryScrollDirection::Up,
                    HistoryEdge::Newer => HistoryScrollDirection::Down,
                }))
    {
        return Task::none();
    }
    let ids = state
        .messages
        .iter()
        .filter(|message| message.can_reference && message.id > 0)
        .map(|message| message.id);
    let boundary = match edge {
        HistoryEdge::Older => ids.min(),
        HistoryEdge::Newer => ids.max(),
    };
    let Some(boundary) = boundary else {
        return Task::none();
    };
    let request_id = state.action_request_id();
    state.history_request = Some((request_id, edge));
    state.history_failed = None;
    state.history_error = None;
    let backend = state.backend.clone();
    Task::perform(
        async move {
            backend
                .load_history_page(viewport.chat_id, boundary, edge, request_id)
                .await
        },
        move |result| Message::HistoryPageQueued { request_id, result },
    )
}

fn fail_history_page(state: &mut State, request_id: u64, message: String) -> Task<Message> {
    if let Some((_, edge)) = state.history_request.filter(|(id, _)| *id == request_id) {
        state.history_request = None;
        state.history_failed = Some(edge);
        state.history_error = Some(message);
        if std::mem::take(&mut state.retry_history_on_failure) {
            return retry_open_history(state);
        }
    }
    Task::none()
}

fn request_read_receipt(state: &mut State) -> Task<Message> {
    let Some(chat) = state.open_chat_id.and_then(|id| state.chat(id)) else {
        return Task::none();
    };
    let message_id = state.history_read.viewed_through;
    if state.read_in_flight.is_some()
        || !state.can_mark_read(chat)
        || message_id <= state.read_threshold(chat)
    {
        return Task::none();
    }

    let address = MessageAddress {
        chat_id: chat.id,
        message_id,
    };
    let request_id = state.action_request_id();
    state.read_in_flight = Some(PendingRead {
        request_id,
        address,
    });
    let backend = state.backend.clone();
    Task::perform(
        async move { backend.mark_read(address, request_id).await },
        move |result| Message::ReadReceiptQueued { request_id, result },
    )
}

fn finish_read_receipt(state: &mut State, request_id: u64, accepted: bool) -> Task<Message> {
    if !state
        .read_in_flight
        .as_ref()
        .is_some_and(|pending| pending.request_id == request_id)
    {
        return Task::none();
    }
    if let Some(pending) = state.read_in_flight.take()
        && state.open_chat_id == Some(pending.address.chat_id)
    {
        let threshold = if accepted {
            &mut state.history_read.accepted_through
        } else {
            &mut state.history_read.failed_through
        };
        *threshold = (*threshold).max(pending.address.message_id);
    }
    request_read_receipt(state)
}

fn request_message_pins(state: &mut State, chat_id: i64, from: Option<i64>) -> Task<Message> {
    let request_id = state.action_request_id();
    if from.is_some() {
        state.pinned.page_request = Some(request_id);
    } else {
        state.pinned.banner_request = Some(request_id);
    }
    let backend = state.backend.clone();
    Task::perform(
        async move { backend.load_pinned(chat_id, request_id, from).await },
        move |result| {
            if result.is_err() {
                Message::PinnedRequestFailed { request_id, from }
            } else {
                Message::DraftCommandQueued
            }
        },
    )
}

fn refresh_message_pins(state: &mut State, chat_id: i64) -> Task<Message> {
    let banner = request_message_pins(state, chat_id, None);
    if state.pinned.list_open {
        Task::batch([banner, update(state, Message::OpenPinnedPage(0))])
    } else {
        banner
    }
}

fn request_message_action(
    state: &State,
    request_id: u64,
    address: MessageAddress,
    action: MessageAction,
) -> Task<Message> {
    let backend = state.backend.clone();
    Task::perform(
        async move { backend.message_action(address, request_id, action).await },
        move |result| Message::ActionQueued { request_id, result },
    )
}

fn apply_reaction_choices(
    state: &mut State,
    request_id: u64,
    result: Result<Box<[ReactionKind]>, String>,
) {
    if state.message_menu.is_some()
        && let Some(menu) = &mut state.reaction_menu
        && menu.request_id == request_id
    {
        menu.choices = Some(result);
    }
}

fn finish_reaction(state: &mut State, request_id: u64, result: Result<(), String>) {
    if let Some(pending) = &state.pending_reaction
        && pending.request_id == request_id
    {
        if state.open_chat_id == Some(pending.address.chat_id) {
            state.reaction_error = result.err();
        }
        state.pending_reaction = None;
    }
}

fn start_message_mutation(
    state: &mut State,
    address: MessageAddress,
    action: MessageAction,
) -> Task<Message> {
    let request_id = state.action_request_id();
    state.pending_mutation = Some(PendingMutation {
        request_id,
        address,
    });
    state.message_action_error = None;
    request_message_action(state, request_id, address, action)
}

fn finish_message_mutation(state: &mut State, request_id: u64, result: Result<(), String>) {
    let Some(pending) = state
        .pending_mutation
        .as_ref()
        .filter(|pending| pending.request_id == request_id)
    else {
        return;
    };
    let address = pending.address;
    state.pending_mutation = None;
    if state.open_chat_id != Some(address.chat_id)
        || state.referenceable_message(address.message_id).is_none()
    {
        return;
    }
    match result {
        Ok(()) => {
            state.delete_confirmation = None;
            restore_composer(state);
            state.message_action_error = None;
        }
        Err(error) => state.message_action_error = Some(error),
    }
}

fn focus_conversation(state: &State) -> Task<Message> {
    let target = if state.attachment_review.is_some() {
        ATTACHMENT_CAPTION_ID
    } else if state.composer_visible() {
        CHAT_COMPOSER_ID
    } else {
        "sidebar-search"
    };
    iced::widget::operation::focus(target)
}

fn restore_composer(state: &mut State) {
    if let Some(edit) = state.edit.take() {
        state.composer = edit.draft;
        state.refresh_composer_has_text();
    }
}

fn apply_message_actions(
    state: &mut State,
    request_id: u64,
    result: Result<MessageActions, String>,
) {
    let Some(menu) = state
        .message_menu
        .filter(|menu| menu.request_id == Some(request_id))
    else {
        return;
    };
    let mut actions = match result {
        Ok(actions) => actions,
        Err(error) => {
            state.message_action_error = Some(error);
            MessageActions::default()
        }
    };
    let message = state.referenceable_message(menu.message_id);
    actions.can_edit &= message.is_some_and(|message| message.is_outgoing && message.is_text);
    let outgoing = message.is_some_and(|message| message.is_outgoing);
    actions.can_delete_for_self &= outgoing;
    actions.can_delete_for_everyone &= outgoing;
    state.message_menu = Some(MessageMenu {
        actions,
        request_id: None,
        ..menu
    });
}

fn take_menu_actions(state: &mut State, message_id: i64) -> MessageActions {
    state
        .message_menu
        .take()
        .filter(|menu| menu.message_id == message_id)
        .map_or_else(MessageActions::default, |menu| menu.actions)
}

fn avatar_source(file_id: i32) -> MediaSource {
    MediaSource::Thumbnail {
        id: file_id,
        format: MediaFormat::Jpeg,
    }
}

fn request_visible_media(state: &mut State) -> Task<Message> {
    let Some(chat_id) = state.open_chat_id else {
        return Task::none();
    };
    request_visible_images(state, VisibleImageScope::History(chat_id))
}

fn request_visible_images(state: &mut State, scope: VisibleImageScope) -> Task<Message> {
    let mut tasks = Vec::new();
    loop {
        let cache = scope.cache(state);
        if cache.pending.len() >= MEDIA_REQUEST_LIMIT {
            break;
        }
        let next = cache.wanted.iter().find(|source| {
            !cache.images.contains_key(*source)
                && !cache
                    .pending
                    .values()
                    .any(|(_, pending)| pending == *source)
        });
        let Some(source) = next.cloned() else { break };
        let request_id = state.action_request_id();
        let cache = scope.cache(state);
        cache
            .pending
            .insert(request_id, (cache.generation, source.clone()));
        let backend = state.backend.clone();
        tasks.push(Task::perform(
            async move {
                match scope {
                    VisibleImageScope::History(chat_id) => {
                        backend
                            .load_media_preview(chat_id, request_id, source)
                            .await
                    }
                    VisibleImageScope::PeerAvatar | VisibleImageScope::Stickers => {
                        backend.load_chat_avatar(request_id, source).await
                    }
                    VisibleImageScope::ChatAvatars => {
                        backend.load_chat_avatar(request_id, source).await
                    }
                }
            },
            move |result| Message::MediaPreviewQueued { request_id, result },
        ));
    }
    Task::batch(tasks)
}

fn finish_media_request(
    state: &mut State,
    request_id: u64,
    pixels: Option<MediaPixels>,
) -> Task<Message> {
    let scope = if state.peer_image.pending.contains_key(&request_id) {
        VisibleImageScope::PeerAvatar
    } else if state.sticker_media.pending.contains_key(&request_id) {
        VisibleImageScope::Stickers
    } else if state.avatars.pending.contains_key(&request_id) {
        VisibleImageScope::ChatAvatars
    } else if let Some(chat_id) = state.open_chat_id {
        VisibleImageScope::History(chat_id)
    } else {
        state.media.pending.remove(&request_id);
        return Task::none();
    };
    let cache = scope.cache(state);
    let Some((generation, source)) = cache.pending.remove(&request_id) else {
        return Task::none();
    };
    if generation == cache.generation && cache.wanted.contains(&source) {
        let handle = pixels.map(|pixels| {
            let rgba = std::sync::Arc::unwrap_or_clone(pixels.rgba);
            image::Handle::from_rgba(pixels.width, pixels.height, rgba)
        });
        cache.images.insert(source, handle);
    }
    request_visible_images(state, scope)
}

fn request_video_preview(state: &mut State) -> Task<Message> {
    let (Some(chat_id), Some((_, source))) = (state.open_chat_id, state.video.target) else {
        return Task::none();
    };
    if state.video.pending.is_some()
        || state.media_viewer.as_ref().is_some_and(|viewer| {
            !matches!(
                (viewer.source, viewer.status),
                (MediaViewSource::Voice { .. }, MediaViewerStatus::Failed(_))
            )
        })
        || state.media_view_job.is_some()
    {
        return Task::none();
    }
    let request_id = state.action_request_id();
    let (sender, cancel) = watch::channel(());
    state.video.pending = Some(PendingVideo {
        request_id,
        cancel: Some(sender),
    });
    let backend = state.backend.clone();
    Task::perform(
        async move {
            backend
                .load_video_preview(chat_id, request_id, source, cancel)
                .await
        },
        move |result| Message::VideoPreviewQueued { request_id, result },
    )
}

fn finish_video_preview(
    state: &mut State,
    request_id: u64,
    frames: Vec<MediaPixels>,
) -> Task<Message> {
    let Some(pending) = state
        .video
        .pending
        .take_if(|pending| pending.request_id == request_id)
    else {
        return Task::none();
    };
    if pending.cancel.is_none() {
        if state.media_viewer.is_some() {
            return request_media_view(state);
        }
        return request_video_preview(state);
    }
    if frames.len() > 1 {
        state.video.frames = frames
            .into_iter()
            .map(|pixels| {
                image::Handle::from_rgba(
                    pixels.width,
                    pixels.height,
                    std::sync::Arc::unwrap_or_clone(pixels.rgba),
                )
            })
            .collect();
        state.video.next_frame = Some(Instant::now() + VIDEO_FRAME_INTERVAL);
    }
    Task::none()
}

fn finish_document(state: &mut State, request_id: u64, result: Result<(), &'static str>) {
    if let Some(job) = state
        .document_job
        .take_if(|job| job.request_id == request_id)
        && state.open_chat_id == Some(job.address.chat_id)
        && (job.cancel.is_some() || result.is_ok())
    {
        state.document_result = Some((job.address, result));
    }
}

fn viewable_media(state: &State, address: MessageAddress) -> Option<&MediaPreview> {
    if state.open_chat_id != Some(address.chat_id) {
        return None;
    }
    let message = state.referenceable_message(address.message_id)?;
    message
        .media
        .as_ref()
        .filter(|media| !media.hidden && !message.media_protected)
}

fn close_media_view(state: &mut State) {
    state.media_viewer = None;
    if let Some(job) = &mut state.media_view_job {
        job.cancel = None;
        job.frames = None;
    }
}

fn video_view_controls(state: &State) -> Option<(&MediaViewer, &watch::Sender<VideoControls>)> {
    let viewer = state.media_viewer()?;
    if !matches!(viewer.source, MediaViewSource::Video { .. })
        || viewer.status != MediaViewerStatus::Transferring(MediaViewProgress::Playing)
    {
        return None;
    }
    Some((viewer, state.media_view_job.as_ref()?.cancel.as_ref()?))
}

fn request_media_view(state: &mut State) -> Task<Message> {
    let Some(viewer) = &state.media_viewer else {
        return Task::none();
    };
    if viewer.status != MediaViewerStatus::Waiting
        || state.media_view_job.is_some()
        || state.video.pending.is_some()
    {
        return Task::none();
    }
    let (address, source) = (viewer.address, viewer.source);
    let request_id = state.action_request_id();
    let (sender, controls) = watch::channel(VideoControls::default());
    let (frames, receiver, watch_frames) = if matches!(source, MediaViewSource::Video { .. }) {
        let (frames, receiver) = watch::channel(VideoUpdate::default());
        let watch_frames = Task::stream(stream::unfold(
            receiver.clone(),
            move |mut receiver| async move {
                receiver.changed().await.ok()?;
                Some((Message::VideoViewUpdated(request_id), receiver))
            },
        ));
        (Some(frames), Some(receiver), watch_frames)
    } else {
        (None, None, Task::none())
    };
    state.media_view_job = Some(PendingMediaView {
        request_id,
        cancel: Some(sender),
        frames: receiver,
    });
    let backend = state.backend.clone();
    Task::batch([
        watch_frames,
        Task::perform(
            async move {
                backend
                    .open_media(address, request_id, source, controls, frames)
                    .await
            },
            move |result| Message::MediaViewQueued { request_id, result },
        ),
    ])
}

fn finish_media_view(
    state: &mut State,
    request_id: u64,
    result: Result<Option<MediaPixels>, &'static str>,
) -> Task<Message> {
    let Some(job) = state
        .media_view_job
        .take_if(|job| job.request_id == request_id)
    else {
        return Task::none();
    };
    if job.cancel.is_none() {
        return if state.media_viewer.is_some() {
            request_media_view(state)
        } else {
            request_video_preview(state)
        };
    }
    let Some(viewer) = &mut state.media_viewer else {
        return Task::none();
    };
    match result {
        Ok(Some(pixels)) => {
            viewer.image = Some(image::Handle::from_rgba(
                pixels.width,
                pixels.height,
                std::sync::Arc::unwrap_or_clone(pixels.rgba),
            ));
            viewer.status = MediaViewerStatus::ShowingPhoto;
        }
        Ok(None) => {
            close_media_view(state);
            return request_video_preview(state);
        }
        Err(error) => {
            viewer.status = MediaViewerStatus::Failed(error);
            return request_video_preview(state);
        }
    }
    Task::none()
}

fn apply_message_content(
    messages: &mut [ChatMessage],
    open_chat_id: Option<i64>,
    address: MessageAddress,
    body: MessageBody,
) {
    let MessageBody {
        text,
        text_runs,
        links,
        is_text,
        mut media,
    } = body;
    let original_index = (open_chat_id == Some(address.chat_id))
        .then(|| {
            messages
                .iter()
                .position(|message| message.id == address.message_id)
        })
        .flatten();
    let snippet = messages
        .iter()
        .any(|message| {
            message.reply.as_ref().is_some_and(|reply| {
                reply.chat_id == address.chat_id
                    && reply.message_id == address.message_id
                    && reply.quote.is_none()
            })
        })
        .then(|| MessagePreview::content_snippet(&text, &text_runs, media.as_ref()));

    if let Some(snippet) = snippet {
        let sender =
            original_index.map(|index| MessagePreview::snippet(&messages[index].sender_name));
        for reply in messages
            .iter_mut()
            .filter_map(|message| message.reply.as_mut())
            .filter(|reply| {
                reply.chat_id == address.chat_id
                    && reply.message_id == address.message_id
                    && reply.quote.is_none()
            })
        {
            let sender_name = reply
                .preview
                .take()
                .and_then(|preview| preview.sender_name)
                .or_else(|| sender.clone());
            reply.resolve(Some(MessagePreview {
                sender_name,
                text: snippet.clone(),
            }));
        }
    }
    if let Some(index) = original_index {
        messages[index].text = text;
        messages[index].text_runs = text_runs;
        messages[index].links = links;
        messages[index].spoilers_revealed = false;
        messages[index].is_text = is_text;
        if messages[index].media_protected
            && let Some(media) = &mut media
        {
            media.hidden = true;
            media.source = None;
            media.video = None;
            media.viewer = None;
        }
        messages[index].media = media;
    }
}

fn apply_message_deletion(
    messages: &mut Vec<ChatMessage>,
    open_chat_id: Option<i64>,
    chat_id: i64,
    deleted: impl Fn(i64) -> bool,
) {
    if open_chat_id == Some(chat_id) {
        messages.retain(|message| !deleted(message.id));
    }
    for reply in messages
        .iter_mut()
        .filter_map(|message| message.reply.as_mut())
    {
        if reply.chat_id == chat_id && deleted(reply.message_id) {
            reply.resolve(None);
        }
    }
}

impl DeleteConfirmation {
    fn permits(&self, scope: DeleteScope) -> bool {
        match scope {
            DeleteScope::ForSelf => self.actions.can_delete_for_self,
            DeleteScope::ForEveryone => self.actions.can_delete_for_everyone,
        }
    }
}

fn refresh_reply_previews(state: &mut State) -> Task<Message> {
    let Some(chat_id) = state.open_chat_id else {
        return Task::none();
    };
    let message_ids =
        collect_reply_lookups(&mut state.messages, chat_id, !state.reply_lookup_pending);
    if message_ids.is_empty() {
        return Task::none();
    }
    state.reply_lookup_pending = true;
    let backend = state.backend.clone();
    Task::perform(
        async move { backend.resolve_replies(chat_id, message_ids).await },
        Message::ReplyLookupQueued,
    )
}

fn collect_reply_lookups(messages: &mut [ChatMessage], chat_id: i64, enqueue: bool) -> Vec<i64> {
    if !messages.iter().any(|message| {
        message
            .reply
            .as_ref()
            .is_some_and(|reply| reply.preview.is_none())
    }) {
        return Vec::new();
    }
    let indexes: HashMap<_, _> = messages
        .iter()
        .enumerate()
        .map(|(index, message)| (message.id, index))
        .collect();
    let mut lookups = Vec::new();
    for index in (0..messages.len()).rev() {
        let message = &messages[index];
        let Some(reply) = message
            .reply
            .as_ref()
            .filter(|reply| reply.preview.is_none())
        else {
            continue;
        };
        let original = (reply.chat_id == chat_id)
            .then(|| indexes.get(&reply.message_id))
            .flatten()
            .map(|&index| &messages[index]);
        if let Some(original) = original {
            let preview = original.reply_preview();
            if let Some(reply) = &mut messages[index].reply {
                reply.resolve(Some(preview));
            }
        } else if enqueue && message.can_reference && lookups.len() < REPLY_LOOKUP_BATCH_SIZE {
            lookups.push(message.id);
        }
    }
    lookups
}

fn apply_reply_previews(
    messages: &mut [ChatMessage],
    previews: impl IntoIterator<Item = (i64, Option<MessagePreview>)>,
) {
    for (message_id, preview) in previews {
        if let Some(reply) = messages
            .iter_mut()
            .find(|message| message.id == message_id)
            .and_then(|message| message.reply.as_mut())
            .filter(|reply| reply.preview.is_none())
        {
            reply.resolve(preview);
        }
    }
}

fn mark_send_failed(state: &mut State, message_id: i64, reason: crate::domain::SendFailure) {
    state.pending_sends.remove(&message_id);
    if let Some(message) = state
        .messages
        .iter_mut()
        .find(|message| message.id == message_id)
    {
        message.send_status = crate::domain::SendStatus::Failed(reason);
    }
}

fn insert_message(messages: &mut Vec<ChatMessage>, message: ChatMessage) {
    if let Some(existing) = messages
        .iter_mut()
        .find(|existing| existing.id == message.id)
    {
        *existing = message;
    } else {
        messages.push(message);
    }
    messages.sort_by_key(|message| (message.date, message.id));
}

fn merge_history_page(existing: &mut Vec<ChatMessage>, older: Vec<ChatMessage>) {
    let mut known_ids: HashSet<_> = existing.iter().map(|message| message.id).collect();
    let mut combined = Vec::with_capacity(existing.len() + older.len());
    combined.extend(
        older
            .into_iter()
            .filter(|message| known_ids.insert(message.id)),
    );
    combined.append(existing);
    combined.sort_by_key(|message| (message.date, message.id));
    *existing = combined;
}

fn replace_history_window(state: &mut State, messages: Vec<ChatMessage>) {
    let pins = history_pin_ids(state);
    for message in state
        .messages
        .drain(..)
        .filter(|message| pins.contains(&message.id))
    {
        if !state.history_pins.iter().any(|pin| pin.id == message.id) {
            state.history_pins.push(message);
        }
    }
    state
        .history_pins
        .retain(|pin| pins.contains(&pin.id) && !messages.iter().any(|row| row.id == pin.id));
    state.messages = messages;
}

fn history_pin_ids(state: &State) -> Vec<i64> {
    [
        state.reply_to,
        state.edit.as_ref().map(|edit| edit.message_id),
        state
            .forward_selection
            .as_ref()
            .map(|selection| selection.message_id),
        state
            .delete_confirmation
            .as_ref()
            .map(|confirmation| confirmation.message_id),
    ]
    .into_iter()
    .chain(state.pending_sends.values().copied())
    .flatten()
    .collect()
}

fn trim_history(state: &mut State, arrival: HistoryEdge) {
    let excess = state.messages.len().saturating_sub(HISTORY_CACHE_LIMIT);
    if excess == 0 {
        return;
    }
    let selected = history_pin_ids(state);
    let keep = |message: &ChatMessage| selected.contains(&message.id);
    state.history_pins.retain(keep);
    let evicted = match arrival {
        HistoryEdge::Older => {
            state.has_newer_messages = true;
            state.messages.drain(HISTORY_CACHE_LIMIT..)
        }
        HistoryEdge::Newer => {
            state.has_older_messages = true;
            state.messages.drain(..excess)
        }
    };
    state.history_pins.extend(evicted.filter(keep));
}

fn insert_live_message(state: &mut State, message: ChatMessage) {
    if state
        .messages
        .iter()
        .any(|existing| existing.id == message.id)
    {
        insert_message(&mut state.messages, message);
    } else if !state.has_newer_messages {
        if state.messages.len() >= HISTORY_CACHE_LIMIT
            && state
                .history_viewport
                .is_some_and(|viewport| viewport.near(HistoryEdge::Older))
        {
            state.has_newer_messages = true;
        } else {
            insert_message(&mut state.messages, message);
            trim_history(state, HistoryEdge::Newer);
        }
    }
}

fn current_unix_timestamp() -> i32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| {
            i32::try_from(duration.as_secs()).unwrap_or(i32::MAX)
        })
}

impl State {
    pub(crate) fn open_chat_can_send_text(&self) -> bool {
        self.open_chat_id.is_some() && self.send_permissions.text
    }

    fn refresh_composer_has_text(&mut self) {
        self.composer_has_text = self
            .composer
            .lines()
            .any(|line| !line.text.trim().is_empty());
    }

    pub(crate) fn composer_visible(&self) -> bool {
        self.open_chat_id.is_some()
            && (self.send_permissions.text
                || self.attachment_button_visible()
                || self.send_permissions.voice
                || self.is_editing()
                || !self.attachments.is_empty())
    }

    pub(crate) fn can_choose_attachments(&self) -> bool {
        self.can_paste_attachments()
            && self.clipboard_paste.is_none()
            && self.attachments.len() < MAX_ATTACHMENTS
    }

    pub(crate) fn can_paste_attachments(&self) -> bool {
        self.attachment_button_visible()
            && self.open_chat_id.is_some()
            && self.delete_confirmation.is_none()
            && self.media_viewer.is_none()
            && self.attachment_picker == AttachmentPicker::Closed
            && self.attachment_preview_request.is_none()
    }

    pub(crate) fn attachment_button_visible(&self) -> bool {
        cfg!(target_os = "linux")
            && !self.is_editing()
            && (self.send_permissions.documents || self.send_permissions.photos)
    }

    pub(crate) fn attachments(&self) -> &[LocalAttachment] {
        &self.attachments
    }

    pub(crate) fn attachment_review(&self) -> Option<&AttachmentReview> {
        self.attachment_review.as_ref()
    }

    pub(crate) fn attachments_preparing(&self) -> bool {
        self.attachment_preview_request.is_some()
    }

    pub(crate) fn attachment_picture(&self, file: &LocalAttachment) -> Option<&AttachmentPicture> {
        self.attachment_review.as_ref()?.pictures.get(file.path())
    }

    pub(crate) fn can_change_photo_mode(&self) -> bool {
        self.send_permissions.documents
            && self.send_permissions.photos
            && self.attachment_review.as_ref().is_some_and(|review| {
                review
                    .pictures
                    .values()
                    .any(|picture| picture.photo.is_some())
            })
    }

    fn photo_to_send(&self, file: &LocalAttachment) -> Option<&(LocalAttachment, (u32, u32))> {
        if self.attachment_review.as_ref()?.as_document {
            return None;
        }
        self.attachment_picture(file)?.photo.as_ref()
    }

    pub(crate) fn can_send_selected_attachments(&self) -> bool {
        self.attachments.iter().all(|file| {
            if self.photo_to_send(file).is_some() {
                self.send_permissions.photos
            } else {
                self.send_permissions.documents
            }
        })
    }

    pub(crate) fn composer_can_submit(&self) -> bool {
        !self.ime_preedit
            && self.delete_confirmation.is_none()
            && self.clipboard_paste.is_none()
            && self.attachment_preview_request.is_none()
            && !matches!(self.attachment_picker, AttachmentPicker::Open(_))
            && if self.is_editing() {
                self.composer_has_text && !self.mutation_pending()
            } else if self.attachments.is_empty() {
                self.composer_has_text
                    && self.open_chat_can_send_text()
                    && self.pending_sends.len() < MAX_PENDING_SENDS
            } else {
                self.can_send_selected_attachments()
                    && self.pending_sends.len() + self.attachments.len() <= MAX_PENDING_SENDS
            }
    }

    pub(crate) fn ime_preedit(&self) -> bool {
        self.ime_preedit
    }

    pub(crate) fn text_permission_known(&self) -> bool {
        self.text_permission_known
    }

    pub(crate) fn emoji_available(&self) -> bool {
        self.composer_visible()
            && self.media_viewer.is_none()
            && self.delete_confirmation.is_none()
            && !(self.is_editing() && self.mutation_pending())
    }

    pub(crate) fn emoji_picker(&self) -> Option<&EmojiPicker> {
        self.emoji_picker.as_ref()
    }

    pub(crate) fn can_send_stickers(&self) -> bool {
        self.open_chat_id.is_some() && self.send_permissions.stickers && !self.is_editing()
    }

    pub(crate) fn can_record_voice(&self) -> bool {
        cfg!(target_os = "linux")
            && self.send_permissions.voice
            && self.open_chat_id.is_some()
            && self.voice.is_none()
            && self.edit.is_none()
            && self.attachment_review.is_none()
    }

    pub(crate) fn voice_capture_status(&self) -> Option<VoiceStatus> {
        Some(match &self.voice.as_ref()?.phase {
            VoicePhase::Recording { seconds, stop, .. } => VoiceStatus::Recording {
                seconds: *seconds,
                stopping: *stop.borrow(),
            },
            VoicePhase::Ready(clip) => VoiceStatus::Ready(clip.seconds),
            VoicePhase::Preview { clip, .. } => VoiceStatus::Preview(clip.seconds),
            VoicePhase::Sending { clip, .. } => VoiceStatus::Sending(clip.seconds),
        })
    }

    pub(crate) fn sticker_picker(&self) -> Option<&StickerPicker> {
        self.sticker_picker.as_ref()
    }

    pub(crate) fn sticker_preview(&self, source: &MediaSource) -> Option<&image::Handle> {
        self.sticker_media
            .images
            .get(source)
            .and_then(Option::as_ref)
    }

    pub(crate) fn recent_emojis(&self) -> &[&'static str] {
        &self.recent_emojis
    }

    pub(crate) fn sidebar_preferred(&self) -> Option<f32> {
        self.sidebar_preferred
    }

    pub(crate) fn sidebar_drag_dock(&self) -> Option<bool> {
        self.sidebar_drag.as_ref().map(|drag| drag.dock)
    }

    pub(crate) fn sidebar_dragging(&self) -> bool {
        self.sidebar_drag.is_some()
    }

    pub(crate) fn account_menu(&self) -> bool {
        self.account_menu
    }

    pub(crate) fn reduce_motion(&self) -> bool {
        self.reduce_motion
    }

    pub(crate) fn color_scheme(&self) -> crate::config::ColorScheme {
        self.color_scheme
    }
    pub(crate) fn authorization_state(&self) -> Option<AuthorizationState> {
        self.authorization_state
    }
    pub(crate) fn connection_state(&self) -> Option<ConnectionState> {
        self.connection_state
    }
    pub(crate) fn phone(&self) -> &str {
        &self.phone
    }
    pub(crate) fn code(&self) -> &str {
        &self.code
    }
    pub(crate) fn password(&self) -> &str {
        &self.password
    }
    pub(crate) fn authorization_pending(&self) -> bool {
        self.authorization_pending.is_some()
    }

    pub(crate) fn authorization_error(&self) -> Option<&str> {
        self.authorization_error.as_deref()
    }
    pub(crate) fn logout_pending(&self) -> bool {
        self.logout_pending
    }
    pub(crate) fn folders(&self) -> &[ChatFolder] {
        &self.folders
    }

    pub(crate) fn chat_list(&self) -> ChatList {
        self.chat_list
    }

    pub(crate) fn link_error(&self) -> Option<&'static str> {
        self.link_error
    }

    pub(crate) fn search(&self) -> Option<&Search> {
        self.search.as_ref()
    }

    pub(crate) fn chats(&self) -> &[ChatSummary] {
        &self.chats
    }
    pub(crate) fn chat(&self, id: i64) -> Option<&ChatSummary> {
        self.chats
            .iter()
            .chain(&self.open_chat_summary)
            .chain(&self.forward_chat_summary)
            .find(|chat| chat.id == id)
    }

    fn chat_entries_mut(&mut self, id: i64) -> impl Iterator<Item = &mut ChatSummary> {
        self.chats
            .iter_mut()
            .chain(&mut self.open_chat_summary)
            .chain(&mut self.forward_chat_summary)
            .filter(move |chat| chat.id == id)
    }

    pub(crate) fn chat_page_loading(&self) -> bool {
        self.chat_pages.pending.is_some()
    }

    pub(crate) fn chat_page_error(&self) -> Option<&str> {
        self.chat_pages.error.as_deref()
    }

    fn can_mark_read(&self, chat: &ChatSummary) -> bool {
        self.authorization_state == Some(AuthorizationState::Ready)
            && self.window_focused
            && self.open_chat_id == Some(chat.id)
            && !self.logout_pending
            && !self.history_loading
            && self.delete_confirmation.is_none()
            && chat.unread_count > 0
    }

    fn read_threshold(&self, chat: &ChatSummary) -> i64 {
        chat.last_read_inbox_message_id
            .max(self.history_read.accepted_through)
            .max(self.history_read.failed_through)
    }

    pub(crate) fn read_after(&self, chat: &ChatSummary) -> Option<i64> {
        self.can_mark_read(chat).then(|| {
            let mut after = self.read_threshold(chat);
            if let Some(pending) = &self.read_in_flight {
                if pending.address.chat_id == chat.id {
                    after = after.max(pending.address.message_id);
                }
                after = after.max(self.history_read.viewed_through);
            }
            after
        })
    }

    pub(crate) fn open_chat_id(&self) -> Option<i64> {
        self.open_chat_id
    }
    pub(crate) fn document_status(&self, address: MessageAddress) -> DocumentStatus {
        if let Some(job) = &self.document_job {
            return if job.address != address {
                DocumentStatus::Busy
            } else if job.cancel.is_some() {
                DocumentStatus::Downloading(job.progress)
            } else {
                DocumentStatus::Cancelling
            };
        }
        match self.document_result {
            Some((target, Ok(()))) if target == address => DocumentStatus::Saved,
            Some((target, Err(error))) if target == address => DocumentStatus::Failed(error),
            _ => DocumentStatus::Ready,
        }
    }

    pub(crate) fn media_viewer(&self) -> Option<&MediaViewer> {
        self.media_viewer
            .as_ref()
            .filter(|viewer| !matches!(viewer.source, MediaViewSource::Voice { .. }))
    }

    pub(crate) fn voice_status(&self, address: MessageAddress) -> Option<MediaViewerStatus> {
        self.media_viewer
            .as_ref()
            .filter(|viewer| {
                viewer.address == address && matches!(viewer.source, MediaViewSource::Voice { .. })
            })
            .map(|viewer| viewer.status)
    }

    pub(crate) fn media_viewer_image<'a>(
        &'a self,
        viewer: &'a MediaViewer,
    ) -> Option<&'a image::Handle> {
        viewer
            .image
            .as_ref()
            .or_else(|| self.media_image(viewable_media(self, viewer.address)?))
    }

    pub(crate) fn video_frame(
        &self,
        message_id: i64,
        media: &MediaPreview,
    ) -> Option<&image::Handle> {
        let source = media.video?;
        if self.video.target != Some((message_id, source)) {
            return None;
        }
        self.video.frames.get(self.video.frame)
    }

    pub(crate) fn video_frame_deadline(&self) -> Option<Instant> {
        self.video.next_frame
    }

    pub(crate) fn pinned_messages(&self) -> &PinnedMessages {
        &self.pinned
    }

    pub(crate) fn can_change_message_pin(&self) -> bool {
        self.pinned.mutation.is_none()
    }

    pub(crate) fn peer_panel_is_group(&self) -> bool {
        self.open_chat_id
            .and_then(|chat| self.chat(chat))
            .is_some_and(|chat| chat.kind == crate::domain::ChatKind::Group)
    }

    pub(crate) fn peer_panel(&self) -> Option<&PeerPanel> {
        self.peer_panel.as_ref()
    }

    pub(crate) fn peer_avatar(&self, file_id: i32) -> Option<&image::Handle> {
        let source = avatar_source(file_id);
        self.peer_image
            .images
            .get(&source)
            .and_then(Option::as_ref)
            .or_else(|| self.avatars.images.get(&source).and_then(Option::as_ref))
    }

    fn effective_mute(&self, chat: &ChatSummary) -> Option<MuteUntil> {
        chat.notifications
            .mute
            .or(self.notification_scopes[chat.notifications.scope.index()])
    }

    pub(crate) fn chat_is_muted(&self, chat: &ChatSummary) -> bool {
        self.effective_mute(chat)
            .is_some_and(|mute| mute.active_at(i64::from(current_unix_timestamp())))
    }

    pub(crate) fn chat_menu(&self) -> Option<(ChatMenu, &ChatSummary)> {
        let menu = self.chat_menu.filter(|menu| menu.list == self.chat_list)?;
        self.chats
            .iter()
            .find(|chat| chat.id == menu.chat_id)
            .map(|chat| (menu, chat))
    }

    pub(crate) fn chat_action_pending(&self) -> bool {
        self.chat_action.is_some()
    }

    pub(crate) fn chat_action_error(&self) -> Option<&'static str> {
        self.chat_action_error
    }

    pub(crate) fn chat_avatar(&self, chat: &ChatSummary) -> Option<&image::Handle> {
        self.avatars
            .images
            .get(&avatar_source(chat.avatar_file_id?))?
            .as_ref()
    }

    pub(crate) fn media_image(&self, media: &MediaPreview) -> Option<&image::Handle> {
        self.media.images.get(media.source.as_ref()?)?.as_ref()
    }
    pub(crate) fn messages(&self) -> &[ChatMessage] {
        &self.messages
    }
    pub(crate) fn history_loading(&self) -> bool {
        self.history_loading
    }
    pub(crate) fn history_page_edge(&self) -> Option<HistoryEdge> {
        self.history_request
            .map(|(_, edge)| edge)
            .or(self.history_failed)
    }

    pub(crate) fn has_newer_history(&self) -> bool {
        self.has_newer_messages
    }
    pub(crate) fn history_error(&self) -> Option<&str> {
        self.history_error.as_deref()
    }
    pub(crate) fn can_show_latest(&self) -> bool {
        !self.messages.is_empty() && (self.jump_to_latest || self.has_newer_messages)
    }

    pub(crate) fn history_highlight(&self) -> Option<(MessageAddress, Instant)> {
        self.history_highlight
    }

    pub(crate) fn unread_divider(&self) -> Option<i64> {
        let boundary = self.unread_snapshot?;
        if self.has_older_messages && self.messages.first()?.id > boundary {
            return None;
        }
        self.messages
            .iter()
            .find(|message| message.id > boundary && message.can_reference && !message.is_outgoing)
            .map(|message| message.id)
    }

    pub(crate) fn at_known_history_start(&self) -> bool {
        !self.has_older_messages
    }

    pub(crate) fn reference_timestamp(&self) -> i32 {
        self.reference_timestamp
    }

    pub(crate) fn history_end_revision(&self) -> u64 {
        self.history_end_revision
    }
    pub(crate) fn referenceable_message(&self, message_id: i64) -> Option<&ChatMessage> {
        self.messages
            .iter()
            .chain(&self.history_pins)
            .find(|message| message.id == message_id && message.can_reference)
    }
    fn action_request_id(&mut self) -> u64 {
        self.next_action_request_id = self.next_action_request_id.wrapping_add(1);
        self.next_action_request_id
    }
    pub(crate) fn is_editing(&self) -> bool {
        self.edit.is_some()
    }
    pub(crate) fn mutation_pending(&self) -> bool {
        self.pending_mutation.is_some()
    }
    pub(crate) fn delete_confirmation(&self) -> Option<&DeleteConfirmation> {
        self.delete_confirmation.as_ref()
    }
    pub(crate) fn message_action_error(&self) -> Option<&str> {
        self.message_action_error.as_deref()
    }
    pub(crate) fn can_restore_draft(&self) -> bool {
        self.drafts.recovery && self.edit.is_none() && !self.composer_has_text
    }

    pub(crate) fn draft_save_failed(&self) -> bool {
        self.drafts.error
    }

    pub(crate) fn reaction_menu(&self) -> Option<&ReactionMenu> {
        self.reaction_menu.as_ref()
    }

    pub(crate) fn reaction_pending(&self) -> bool {
        self.pending_reaction.is_some()
    }

    pub(crate) fn reaction_error(&self) -> Option<&str> {
        self.reaction_error.as_deref()
    }

    pub(crate) fn message_menu(&self) -> Option<MessageMenu> {
        self.message_menu
            .filter(|menu| self.referenceable_message(menu.message_id).is_some())
    }
    pub(crate) fn reply_message(&self) -> Option<&ChatMessage> {
        self.reply_to.and_then(|id| self.referenceable_message(id))
    }
    pub(crate) fn forward_message(&self) -> Option<&ChatMessage> {
        self.forward_selection
            .as_ref()
            .and_then(|selection| self.referenceable_message(selection.message_id))
    }
    pub(crate) fn forward_selection(&self) -> Option<&ForwardSelection> {
        self.forward_selection.as_ref()
    }
    pub(crate) fn can_forward_to(&self, chat_id: i64) -> bool {
        !self.forward_pending
            && self.open_chat_id != Some(chat_id)
            && self
                .chat(chat_id)
                .is_some_and(|chat| chat.can_receive_forwards)
    }
    pub(crate) fn forward_pending(&self) -> bool {
        self.forward_pending
    }
    pub(crate) fn forward_status(&self) -> Option<&str> {
        self.forward_status.as_deref()
    }
    pub(crate) fn composer(&self) -> &text_editor::Content {
        &self.composer
    }
    pub(crate) fn send_error(&self) -> Option<&str> {
        self.send_error.as_deref()
    }
}

#[cfg(test)]
pub(crate) fn visual_history_page(state: &mut State, messages: Vec<ChatMessage>) {
    let request_id = state.action_request_id();
    // Headless fixtures can model longer histories than the runtime cache.
    merge_history_page(&mut state.messages, messages);
    state.history_request = Some((request_id, HistoryEdge::Older));
    drop(update(
        state,
        Message::BackendEvent(BackendEvent::HistoryPageLoaded {
            request_id,
            messages: Vec::new(),
            has_more: true,
        }),
    ));
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) fn visual_attachment_review(state: &mut State, image: &MediaPixels) {
    let path = String::from("/tmp/Coastal trail.png");
    drop(add_attachments(
        state,
        [LocalAttachment::from(path.clone())],
    ));
    let request_id = state.attachment_preview_request.as_ref().unwrap().0;
    let picture = AttachmentPicture {
        thumbnail: image::Handle::from_rgba(image.width, image.height, image.rgba.as_ref().clone()),
        photo: Some((
            LocalAttachment::from("/tmp/photo.jpg".to_owned()),
            (image.width, image.height),
        )),
    };
    drop(update(
        state,
        Message::AttachmentPreviews {
            request_id,
            pictures: [(path, picture)].into(),
        },
    ));
}

#[cfg(any(test, feature = "native-perf"))]
pub(crate) fn visual_fixture(
    scheme: crate::config::ColorScheme,
    chats: Vec<ChatSummary>,
    messages: Vec<ChatMessage>,
) -> State {
    let (mut state, _) = boot(Adapter::fixture(), scheme);
    state.authorization_state = Some(AuthorizationState::Ready);
    state.open_chat_id = chats.first().map(|chat| chat.id);
    state.send_permissions = SendPermissions {
        text: true,
        documents: true,
        photos: true,
        stickers: true,
        voice: true,
    };
    state.text_permission_known = true;
    state.reference_timestamp = messages
        .iter()
        .map(|message| message.date)
        .chain(chats.iter().filter_map(|chat| chat.last_message_date))
        .max()
        .unwrap_or(1_761_819_600);
    state.unread_snapshot = chats
        .first()
        .filter(|chat| chat.unread_count > 0 && chat.last_read_inbox_message_id > 0)
        .map(|chat| chat.last_read_inbox_message_id);
    state.chats = chats;
    state.messages = messages;
    state
}

#[cfg(any(test, feature = "native-perf"))]
pub(crate) fn visual_open_history(
    state: &mut State,
    chat_id: i64,
    messages: Vec<ChatMessage>,
    has_older_messages: bool,
) -> Task<Message> {
    let request_id = state.history_open_request.unwrap_or_else(|| {
        let id = state.action_request_id();
        state.history_open_request = Some(id);
        id
    });
    update(
        state,
        Message::BackendEvent(BackendEvent::ChatHistoryLoaded {
            chat_id,
            request_id,
            messages,
            has_older_messages,
        }),
    )
}

#[cfg(any(test, feature = "native-perf"))]
pub(crate) fn visual_media_pixels(state: &mut State, source: MediaSource, pixels: MediaPixels) {
    let handle = image::Handle::from_rgba(
        pixels.width,
        pixels.height,
        std::sync::Arc::unwrap_or_clone(pixels.rgba),
    );
    state.media.images.insert(source, Some(handle));
}

#[cfg(any(test, feature = "native-perf"))]
pub(crate) fn visual_document_progress(
    state: &mut State,
    address: MessageAddress,
    failed: bool,
) -> Task<Message> {
    if state.document_job.is_none() {
        drop(update(state, Message::DownloadDocument(address)));
    }
    let Some(job) = &state.document_job else {
        return Task::none();
    };
    let request_id = job.request_id;
    if failed {
        update(
            state,
            Message::BackendEvent(BackendEvent::DocumentFinished {
                request_id,
                result: Err("The connection was interrupted."),
            }),
        )
    } else {
        update(
            state,
            Message::BackendEvent(BackendEvent::DocumentProgress {
                request_id,
                progress: DownloadProgress {
                    downloaded: 830_000,
                    total: Some(2_150_800),
                },
            }),
        )
    }
}

#[cfg(feature = "native-perf")]
pub(crate) fn visual_demo_update(state: &mut State, message: Message) -> Task<Message> {
    use crate::domain::SearchHit;
    match message {
        Message::SubmitSearch => {
            drop(update(state, Message::SubmitSearch));
            let Some(search) = state.search.as_ref() else {
                return Task::none();
            };
            let Some((request_id, _)) = search.pending else {
                return Task::none();
            };
            let query = search.query.trim().to_lowercase();
            let hits = state
                .messages
                .iter()
                .filter(|message| message.text.to_lowercase().contains(&query))
                .take(15)
                .map(|message| SearchHit {
                    chat_id: state.open_chat_id.unwrap_or(1),
                    message_id: Some(message.id),
                    chat_title: state
                        .open_chat_id
                        .and_then(|id| state.chat(id))
                        .map_or("Chat", |chat| &chat.title)
                        .into(),
                    snippet: Some(message.snippet()),
                })
                .collect();
            update(
                state,
                Message::BackendEvent(BackendEvent::SearchFinished {
                    request_id,
                    result: Ok(SearchPage {
                        hits,
                        next: None,
                        chats_unavailable: false,
                        messages_unavailable: false,
                    }),
                }),
            )
        }
        Message::OpenSearchHit {
            chat_id,
            message_id: Some(message_id),
        } if state.open_chat_id == Some(chat_id) => {
            state.search = None;
            update(
                state,
                Message::GoToReply(MessageAddress {
                    chat_id,
                    message_id,
                }),
            )
        }
        Message::OpenMessageMenu { .. } => {
            drop(update(state, message));
            if let Some(menu) = state.message_menu
                && let Some(request_id) = menu.request_id
            {
                apply_message_actions(
                    state,
                    request_id,
                    Ok(MessageActions {
                        can_edit: true,
                        can_pin: true,
                        can_delete_for_self: true,
                        can_delete_for_everyone: true,
                    }),
                );
            }
            Task::none()
        }
        Message::DownloadDocument(address) => visual_document_progress(state, address, false),
        Message::CancelDocument(address) => {
            drop(update(state, Message::CancelDocument(address)));
            if let Some(job) = &state.document_job {
                finish_document(state, job.request_id, Err("Download cancelled"));
            }
            Task::none()
        }
        Message::Submit => {
            drop(update(state, Message::Submit));
            let Some(chat_id) = state.open_chat_id else {
                return Task::none();
            };
            if let Some(mut sent) = state
                .messages
                .iter()
                .rev()
                .find(|message| message.send_status == crate::domain::SendStatus::Sending)
                .cloned()
            {
                let old_message_id = sent.id;
                sent.id = state
                    .messages
                    .iter()
                    .map(|message| message.id)
                    .max()
                    .unwrap_or(0)
                    + 1;
                sent.can_reference = true;
                sent.send_status = crate::domain::SendStatus::Sent;
                return update(
                    state,
                    Message::BackendEvent(BackendEvent::MessageSendResolved {
                        chat_id,
                        old_message_id,
                        local_message_id: Some(old_message_id),
                        message: Box::new(sent),
                    }),
                );
            }
            Task::none()
        }
        message => update(state, message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::TextRun;

    #[test]
    fn earlier_open_does_not_repaint_same_chat_after_returning() {
        let mut state = visual_fixture(
            Default::default(),
            vec![unread_chat(1), unread_chat(2)],
            Vec::new(),
        );
        drop(update(&mut state, Message::OpenChat(2)));
        let stale = state.history_open_request.unwrap();
        drop(update(&mut state, Message::OpenChat(1)));
        drop(update(&mut state, Message::OpenChat(2)));
        let current = state.history_open_request.unwrap();
        assert_ne!(stale, current);
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatHistoryLoaded {
                chat_id: 2,
                request_id: stale,
                messages: vec![message(99)],
                has_older_messages: false,
            }),
        ));
        assert!(state.messages.is_empty() && state.history_loading);
        drop(visual_open_history(
            &mut state,
            2,
            vec![message(100)],
            false,
        ));
        assert_eq!(state.messages[0].id, 100);
    }

    #[test]
    fn emoji_replaces_selection_and_escape_closes_one_layer() {
        let mut state = visual_fixture(Default::default(), vec![unread_chat(1)], Vec::new());
        state.composer = text_editor::Content::with_text("replace me");
        drop(update(
            &mut state,
            Message::ComposerAction(text_editor::Action::SelectAll),
        ));
        drop(update(&mut state, Message::OpenSearch(SearchScope::Global)));
        drop(update(&mut state, Message::ToggleEmoji));
        drop(update(&mut state, Message::InsertEmoji("👩‍💻")));
        assert_eq!(state.composer.text().trim_end(), "👩‍💻");
        assert_eq!(state.recent_emojis(), &["👩‍💻"]);
        assert!(state.composer_can_submit());
        drop(update(&mut state, Message::Escape));
        assert!(state.emoji_picker().is_none());
        assert!(state.search().is_some());
        drop(update(&mut state, Message::Escape));
        assert!(state.search().is_none());
    }

    #[test]
    fn close_request_hands_off_the_active_recorder_without_waiting() {
        let (mut state, _) = boot(Adapter::fixture(), Default::default());
        let (shutdown, mut stopping_voice) = mpsc::unbounded_channel();
        state.voice_shutdown = Some(shutdown);
        let (stop, recording) = watch::channel(false);
        let (finished, done) = oneshot::channel();
        state.voice = Some(VoiceSession {
            chat_id: 1,
            request_id: 1,
            phase: VoicePhase::Recording {
                seconds: 1,
                stop,
                done,
            },
        });
        let id = window::Id::unique();
        assert_eq!(
            update(&mut state, Message::WindowCloseRequested(id)).units(),
            1
        );
        assert!(state.closing_window);
        assert!(recording.has_changed().is_err());
        let mut worker = stopping_voice.try_recv().unwrap();
        assert_eq!(worker.try_recv(), Err(oneshot::error::TryRecvError::Empty));
        assert_eq!(
            update(&mut state, Message::WindowCloseRequested(id)).units(),
            0
        );
        finished.send(()).unwrap();
        assert_eq!(worker.try_recv(), Ok(()));
    }

    #[test]
    fn reconnect_retries_read_requests_once_and_preserves_the_draft() {
        let mut state = visual_fixture(Default::default(), vec![unread_chat(10)], vec![]);
        state.composer = text_editor::Content::with_text("Unsent draft");
        let connection = |value| Message::BackendEvent(BackendEvent::ConnectionChanged(value));
        drop(update(&mut state, connection(ConnectionState::Offline)));
        drop(request_next_chat_page(&mut state));
        let original_page = state.chat_pages.pending.unwrap().0.request_id;
        state.history_error = Some("History timed out".into());

        assert_eq!(
            update(&mut state, connection(ConnectionState::Online)).units(),
            1
        );
        assert!(state.history_loading);
        assert_eq!(state.composer().text(), "Unsent draft");
        assert!(state.pending_sends.is_empty());

        let page_failure = |request_id| {
            Message::BackendEvent(BackendEvent::ChatPageFailed {
                request_id,
                message: "Dialogs timed out".into(),
            })
        };
        assert_eq!(update(&mut state, page_failure(original_page)).units(), 1);
        let retried_page = state.chat_pages.pending.unwrap().0.request_id;
        assert_ne!(original_page, retried_page);
        assert_eq!(update(&mut state, page_failure(retried_page)).units(), 0);
        assert_eq!(
            update(&mut state, connection(ConnectionState::Online)).units(),
            0
        );
        assert!(state.chat_pages.pending.is_none());
    }

    #[test]
    fn text_permission_only_changes_the_open_chat_and_blocks_sending() {
        let mut state = visual_fixture(Default::default(), vec![unread_chat(10)], vec![]);
        state.composer = text_editor::Content::with_text("Draft");
        for (chat_id, expected) in [(11, true), (10, false)] {
            drop(update(
                &mut state,
                Message::BackendEvent(BackendEvent::ChatSendPermissions {
                    chat_id,
                    permissions: SendPermissions::default(),
                }),
            ));
            assert_eq!(state.open_chat_can_send_text(), expected);
        }
        assert_eq!(update(&mut state, Message::Submit).units(), 0);
        assert_eq!(state.composer().text(), "Draft");
        assert!(state.messages.is_empty());
    }

    #[test]
    fn attachment_picker_cancellation_keeps_the_draft_and_switching_discards_it() {
        let mut state = visual_fixture(
            Default::default(),
            vec![unread_chat(1), unread_chat(2)],
            vec![],
        );
        state
            .attachments
            .push("/tmp/existing.txt".to_owned().into());
        state.attachment_picker = AttachmentPicker::Open(1);
        drop(update(&mut state, Message::AttachmentsChosen(Ok(vec![]))));
        assert_eq!(state.attachments()[0].path(), "/tmp/existing.txt");

        state.attachment_picker = AttachmentPicker::Open(1);
        drop(update(&mut state, Message::OpenChat(2)));
        drop(update(&mut state, Message::OpenChat(1)));
        state.send_permissions.documents = true;
        drop(update(
            &mut state,
            Message::AttachmentsChosen(Ok(vec!["/tmp/stale.txt".into()])),
        ));
        assert!(state.attachments().is_empty());
        assert!(state.attachment_picker == AttachmentPicker::Closed);
    }

    #[test]
    fn picker_output_handles_multiple_paths_and_rejects_oversized_selections() {
        let separator = "-ticed-selection-";
        let root = env!("CARGO_MANIFEST_DIR");
        let files = [format!("{root}/Cargo.toml"), format!("{root}/README.md")];
        let selection = format!("{}\n", files.join(separator));
        assert_eq!(
            parse_attachment_paths(selection.as_bytes(), separator).unwrap(),
            files
        );
        let oversized = vec![files[0].as_str(); MAX_ATTACHMENTS + 1].join(separator);
        assert!(matches!(
            parse_attachment_paths(oversized.as_bytes(), separator),
            Err(AttachmentPickerError::TooManyFiles)
        ));
    }

    #[test]
    fn image_review_preserves_draft_on_cancel_and_uses_caption_on_send() {
        use ::image::ImageEncoder as _;

        let mut png = Vec::new();
        let pixels = ::image::RgbaImage::from_pixel(800, 400, ::image::Rgba([90, 150, 210, 255]));
        ::image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&pixels, 800, 400, ::image::ExtendedColorType::Rgba8)
            .unwrap();
        let original = LocalAttachment::stage_png(&png).unwrap();
        let path = original.path().to_owned();
        let mut state = visual_fixture(Default::default(), vec![unread_chat(1)], vec![]);
        state.composer = text_editor::Content::with_text("Draft");
        for choice in [None, Some(false), Some(true)] {
            drop(add_attachments(&mut state, [original.clone()]));
            let request_id = state.attachment_preview_request.as_ref().unwrap().0;
            assert!(!state.composer_can_submit());
            let picture = prepare_attachment_picture(&original, true).unwrap();
            assert!(matches!(
                &picture.thumbnail,
                image::Handle::Rgba {
                    width: 512,
                    height: 256,
                    ..
                }
            ));
            let (jpeg, dimensions) = picture.photo.as_ref().unwrap();
            assert_eq!(*dimensions, (800, 400));
            assert!(
                std::fs::read(jpeg.path())
                    .unwrap()
                    .starts_with(&[0xff, 0xd8])
            );
            drop(update(
                &mut state,
                Message::AttachmentPreviews {
                    request_id,
                    pictures: [(path.clone(), picture)].into(),
                },
            ));
            let review = state.attachment_review().unwrap();
            assert_eq!(review.caption.text(), state.composer.text());
            assert!(!review.as_document);
            for action in [
                text_editor::Action::SelectAll,
                text_editor::Action::Edit(text_editor::Edit::Paste("Caption".to_owned().into())),
            ] {
                drop(update(&mut state, Message::AttachmentCaption(action)));
            }
            if let Some(as_document) = choice {
                drop(update(
                    &mut state,
                    Message::SendImagesAsDocuments(as_document),
                ));
                assert_eq!(state.photo_to_send(&original).is_none(), as_document);
                assert_eq!(update(&mut state, Message::Submit).units(), 1);
                let kind = if as_document {
                    crate::domain::MediaKind::Document
                } else {
                    crate::domain::MediaKind::Photo
                };
                assert!(state.messages().iter().any(|message| {
                    message.text == "Caption"
                        && message
                            .media
                            .as_ref()
                            .is_some_and(|media| media.kind == kind)
                }));
            } else {
                drop(update(&mut state, Message::CancelAttachmentReview));
                assert_eq!(state.composer.text(), "Draft");
            }
            assert!(state.attachment_review().is_none());
            assert!(state.attachments.is_empty());
        }
    }

    #[test]
    fn clipboard_uri_lists_use_only_local_files_and_decode_escaped_names() {
        let root = env!("CARGO_MANIFEST_DIR")
            .replace('%', "%25")
            .replace(' ', "%20");
        let copied = format!(
            "cut\r\n# copied from a file manager\r\nfile://{root}/Cargo.toml\r\nhttps://example.com/a\r\nfile://remote{root}/Cargo.toml\r\nfile://localhost{root}/README.md\r\nfile://{root}/Cargo.toml\r\n"
        );
        let root = env!("CARGO_MANIFEST_DIR");
        assert_eq!(
            parse_clipboard_file_list(copied.as_bytes()).unwrap(),
            [format!("{root}/Cargo.toml"), format!("{root}/README.md")]
        );
        assert_eq!(
            decode_clipboard_file_path("/tmp/%D1%84%D0%B0%D0%B9%D0%BB%20%23%25.txt").unwrap(),
            "/tmp/файл #%.txt"
        );
        assert!(decode_clipboard_file_path("/tmp/bad%2").is_err());
        assert!(
            parse_clipboard_file_list(b"https://example.com/a\r\n")
                .unwrap()
                .is_empty()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn clipboard_uses_copied_files_or_stages_png_until_the_last_owner_releases_it() {
        use base64::prelude::*;

        let file_uri = format!("file://{}/Cargo.toml\r\n", env!("CARGO_MANIFEST_DIR"));
        let files = read_attachment_formats(|mime| match mime {
            None => Ok(Some(b"image/png\ntext/uri-list".to_vec())),
            Some("text/uri-list") => Ok(Some(file_uri.as_bytes().to_vec())),
            _ => panic!("file list should take precedence"),
        })
        .unwrap();
        assert_eq!(files[0].name(), "Cargo.toml");
        assert!(!files[0].is_staged());

        let png = BASE64_STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p1sAAAAASUVORK5CYII=").unwrap();
        let files = read_attachment_formats(|mime| match mime {
            None => Ok(Some(b"image/png".to_vec())),
            Some("image/png") => Ok(Some(png.clone())),
            _ => panic!("expected a PNG request"),
        })
        .unwrap();
        let file = files[0].clone();
        let path = std::path::PathBuf::from(file.path());
        let mut state = visual_fixture(Default::default(), vec![unread_chat(1)], vec![]);
        state.clipboard_paste = Some(1);
        drop(update(
            &mut state,
            Message::ClipboardPasteReady {
                request_id: 1,
                files: Ok(files),
                text: None,
            },
        ));
        assert_eq!(state.attachments()[0].name(), "clipboard.png");
        assert_eq!(std::fs::read(&path).unwrap(), png);
        drop(update(&mut state, Message::RemoveAttachment(0)));
        assert!(path.is_file());
        drop(file);
        crate::domain::flush_clipboard_cleanup();
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists());
    }

    #[test]
    fn clipboard_files_and_plain_text_go_to_the_correct_composer() {
        let mut state = visual_fixture(
            Default::default(),
            vec![unread_chat(1), unread_chat(2)],
            vec![],
        );
        state.composer = text_editor::Content::with_text("Draft");
        state.clipboard_paste = Some(1);
        drop(update(
            &mut state,
            Message::ClipboardPasteReady {
                request_id: 1,
                files: Ok(vec![
                    "/tmp/a.txt".to_owned().into(),
                    "/tmp/b.txt".to_owned().into(),
                ]),
                text: Some("file:///tmp/a.txt\nfile:///tmp/b.txt".into()),
            },
        ));
        assert!(
            state
                .attachments()
                .iter()
                .map(LocalAttachment::path)
                .eq(["/tmp/a.txt", "/tmp/b.txt"])
        );
        assert_eq!(state.composer().text(), "Draft");

        drop(update(
            &mut state,
            Message::ComposerAction(text_editor::Action::SelectAll),
        ));
        state.clipboard_paste = Some(2);
        drop(update(
            &mut state,
            Message::ClipboardPasteReady {
                request_id: 2,
                files: Ok(vec![]),
                text: Some("Plain text".into()),
            },
        ));
        assert_eq!(state.composer().text(), "Plain text");

        state.clipboard_paste = Some(3);
        drop(update(&mut state, Message::OpenChat(2)));
        drop(update(&mut state, Message::OpenChat(1)));
        state.send_permissions.documents = true;
        drop(update(
            &mut state,
            Message::ClipboardPasteReady {
                request_id: 3,
                files: Ok(vec!["/tmp/stale.txt".to_owned().into()]),
                text: None,
            },
        ));
        assert!(state.attachments().is_empty());
    }

    #[test]
    fn attachments_send_in_order_with_one_caption_and_keep_the_reply() {
        use crate::domain::{SendFailure, SendStatus};

        let mut state = visual_fixture(Default::default(), vec![unread_chat(1)], vec![message(42)]);
        state.send_permissions.text = false;
        state.composer = text_editor::Content::with_text("Caption");
        state.reply_to = Some(42);
        state.attachments = vec![
            "/tmp/first.pdf".to_owned().into(),
            "/tmp/second.txt".to_owned().into(),
        ];

        assert!(state.composer_can_submit());
        assert_eq!(update(&mut state, Message::Submit).units(), 1);
        assert!(state.attachments().is_empty());
        let documents: Vec<_> = state
            .messages
            .iter()
            .filter(|message| message.id < 0)
            .collect();
        assert_eq!(documents.len(), 2);
        let ids: Vec<_> = documents.iter().map(|message| message.id).collect();
        for (document, (name, caption)) in documents
            .iter()
            .zip([("first.pdf", "Caption"), ("second.txt", "")])
        {
            let media = document.media.as_ref().unwrap();
            assert_eq!(&*media.document.as_ref().unwrap().name, name);
            assert_eq!(document.text, caption);
            assert_eq!(document.reply.as_ref().unwrap().message_id, 42);
            assert_eq!(document.send_status, SendStatus::Sending);
        }

        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::MessageSendRejected {
                chat_id: 1,
                message_id: ids[0],
                reason: SendFailure::Rejected,
            }),
        ));
        assert_eq!(
            state
                .messages
                .iter()
                .find(|message| message.id == ids[0])
                .unwrap()
                .send_status,
            SendStatus::Failed(SendFailure::Rejected)
        );
        assert!(!state.pending_sends.contains_key(&ids[0]));
        assert!(state.pending_sends.contains_key(&ids[1]));
    }

    #[test]
    fn media_viewer_cancels_inline_video_and_ignores_a_result_after_escape() {
        let (mut state, _) = boot(Adapter::fixture(), crate::config::ColorScheme::Light);
        state.open_chat_id = Some(1);
        let address = MessageAddress {
            chat_id: 1,
            message_id: 7,
        };
        let mut photo = message(7);
        photo.media = Some(MediaPreview {
            kind: crate::domain::MediaKind::Photo,
            width: 640,
            height: 480,
            hidden: false,
            caption_above: false,
            source: None,
            video: None,
            viewer: Some(MediaViewSource::Photo { file_id: Some(70) }),
            document: None,
        });
        state.messages.push(photo);
        let inline = VideoPreviewSource {
            animated_thumbnail: None,
            video_file: Some(80),
            width: 160,
            height: 90,
        };
        drop(update(
            &mut state,
            Message::VisibleVideoChanged {
                chat_id: 1,
                target: Some((8, inline)),
            },
        ));
        let inline_job = state.video.pending.as_ref().unwrap().request_id;
        assert_eq!(update(&mut state, Message::OpenMedia(address)).units(), 0);
        assert!(state.video.pending.as_ref().unwrap().cancel.is_none());
        assert_eq!(
            state.media_viewer().unwrap().status,
            MediaViewerStatus::Waiting
        );
        assert_eq!(
            finish_video_preview(&mut state, inline_job, Vec::new()).units(),
            1
        );

        let first = state.media_view_job.as_ref().unwrap().request_id;
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::MediaViewProgress {
                request_id: first,
                progress: MediaViewProgress::Downloading {
                    downloaded: 5,
                    total: Some(10),
                },
            }),
        ));
        assert_eq!(
            state.media_viewer().unwrap().status,
            MediaViewerStatus::Transferring(MediaViewProgress::Downloading {
                downloaded: 5,
                total: Some(10)
            }),
        );
        drop(update(&mut state, Message::Escape));
        assert!(state.media_viewer().is_none());
        assert!(state.media_view_job.as_ref().unwrap().cancel.is_none());

        drop(update(&mut state, Message::OpenMedia(address)));
        let pixels = || MediaPixels {
            width: 1,
            height: 1,
            rgba: std::sync::Arc::new(vec![255; 4]),
        };
        assert_eq!(
            finish_media_view(&mut state, first, Ok(Some(pixels()))).units(),
            1
        );
        assert!(
            state
                .media_viewer_image(state.media_viewer().unwrap())
                .is_none()
        );
        let second = state.media_view_job.as_ref().unwrap().request_id;
        drop(finish_media_view(&mut state, second, Ok(Some(pixels()))));
        assert_eq!(
            state.media_viewer().unwrap().status,
            MediaViewerStatus::ShowingPhoto
        );
        assert!(
            state
                .media_viewer_image(state.media_viewer().unwrap())
                .is_some()
        );

        drop(update(&mut state, Message::CloseMedia));
        state.messages[0].media.as_mut().unwrap().hidden = true;
        drop(update(&mut state, Message::OpenMedia(address)));
        assert!(state.media_viewer().is_none());
    }

    #[test]
    fn voice_playback_replaces_the_previous_request_and_stops_on_chat_switch() {
        let (mut state, _) = boot(Adapter::fixture(), crate::config::ColorScheme::Light);
        state.open_chat_id = Some(1);
        for id in [7, 8] {
            let mut entry = message(id);
            entry.media = Some(MediaPreview {
                kind: crate::domain::MediaKind::Voice {
                    duration_seconds: 20,
                },
                width: 4,
                height: 3,
                hidden: false,
                caption_above: false,
                source: None,
                video: None,
                viewer: Some(MediaViewSource::Voice { file_id: id as i32 }),
                document: None,
            });
            state.messages.push(entry);
        }
        let address = |message_id| MessageAddress {
            chat_id: 1,
            message_id,
        };
        assert_eq!(
            update(&mut state, Message::OpenMedia(address(7))).units(),
            1
        );
        assert_eq!(
            state.voice_status(address(7)),
            Some(MediaViewerStatus::Waiting)
        );
        assert!(state.media_viewer().is_none());
        let first = state.media_view_job.as_ref().unwrap().request_id;

        assert_eq!(
            update(&mut state, Message::OpenMedia(address(8))).units(),
            0
        );
        assert!(state.media_view_job.as_ref().unwrap().cancel.is_none());
        assert_eq!(finish_media_view(&mut state, first, Ok(None)).units(), 1);
        let second = state.media_view_job.as_ref().unwrap().request_id;
        assert_ne!(first, second);
        drop(finish_media_view(
            &mut state,
            first,
            Err("Previous playback failed."),
        ));
        assert_eq!(
            state.voice_status(address(8)),
            Some(MediaViewerStatus::Waiting)
        );

        drop(update(&mut state, Message::StopVoice(address(7))));
        assert_eq!(
            state.voice_status(address(8)),
            Some(MediaViewerStatus::Waiting)
        );
        drop(update(&mut state, Message::StopVoice(address(8))));
        assert_eq!(state.voice_status(address(8)), None);
        assert!(state.media_view_job.as_ref().unwrap().cancel.is_none());
        drop(finish_media_view(&mut state, second, Ok(None)));

        assert_eq!(
            update(&mut state, Message::OpenMedia(address(7))).units(),
            1
        );
        drop(open_conversation(&mut state, 2, None));
        assert_eq!(state.voice_status(address(7)), None);
        assert!(state.media_view_job.as_ref().unwrap().cancel.is_none());
    }

    #[test]
    fn video_view_loads_the_latest_frame_and_closes_its_controls() {
        let (mut state, _) = boot(Adapter::fixture(), crate::config::ColorScheme::Light);
        state.open_chat_id = Some(1);
        let address = MessageAddress {
            chat_id: 1,
            message_id: 7,
        };
        let mut entry = message(7);
        entry.media = Some(MediaPreview {
            kind: crate::domain::MediaKind::Video {
                duration_seconds: 5,
            },
            width: 640,
            height: 360,
            hidden: false,
            caption_above: false,
            source: None,
            video: None,
            viewer: Some(MediaViewSource::Video { file_id: 70 }),
            document: None,
        });
        state.messages.push(entry);
        assert_eq!(update(&mut state, Message::OpenMedia(address)).units(), 2);
        let (frames, receiver) = watch::channel(VideoUpdate::default());
        let job = state.media_view_job.as_mut().unwrap();
        let mut controls = job.cancel.as_ref().unwrap().subscribe();
        let request_id = job.request_id;
        job.frames = Some(receiver);
        frames.send_modify(|video| {
            video.frame_number = 2;
            video.timeline.duration_ms = 5000;
            video.frame = Some(MediaPixels {
                width: 1,
                height: 1,
                rgba: std::sync::Arc::new(vec![255; 4]),
            });
        });
        drop(update(
            &mut state,
            Message::VideoViewUpdated(request_id.wrapping_add(1)),
        ));
        assert!(state.media_viewer().unwrap().image.is_none());
        drop(update(&mut state, Message::VideoViewUpdated(request_id)));
        let viewer = state.media_viewer().unwrap();
        assert!(viewer.image.is_some());
        assert_eq!(
            viewer.status,
            MediaViewerStatus::Transferring(MediaViewProgress::Playing)
        );

        drop(update(&mut state, Message::ToggleVideoPause));
        drop(update(&mut state, Message::SeekVideo(7000)));
        let desired = *controls.borrow_and_update();
        assert!(desired.paused);
        assert_eq!(desired.seek, Some((0, 5000)));

        drop(update(&mut state, Message::CloseMedia));
        assert!(controls.has_changed().is_err());
        drop(update(&mut state, Message::VideoViewUpdated(request_id)));
        assert!(state.media_viewer().is_none());
    }

    #[test]
    fn autoplay_advances_frames_and_discards_results_after_scrolling_away() {
        let (mut state, _) = boot(Adapter::fixture(), crate::config::ColorScheme::Light);
        state.open_chat_id = Some(1);
        let target = |id| {
            Some((
                id,
                VideoPreviewSource {
                    animated_thumbnail: None,
                    video_file: Some(id as i32),
                    width: 160,
                    height: 90,
                },
            ))
        };
        let select = |state: &mut State, target| {
            update(state, Message::VisibleVideoChanged { chat_id: 1, target })
        };
        let frames = || {
            (0..2)
                .map(|channel| MediaPixels {
                    width: 1,
                    height: 1,
                    rgba: std::sync::Arc::new(vec![channel, 0, 0, 255]),
                })
                .collect()
        };

        assert_eq!(select(&mut state, target(2)).units(), 1);
        let first = state.video.pending.as_ref().unwrap().request_id;
        assert_eq!(select(&mut state, target(3)).units(), 0);
        assert!(state.video.pending.as_ref().unwrap().cancel.is_none());
        assert_eq!(finish_video_preview(&mut state, first, frames()).units(), 1);
        assert!(state.video.frames.is_empty());

        let second = state.video.pending.as_ref().unwrap().request_id;
        drop(finish_video_preview(&mut state, second, frames()));
        let deadline = state.video.next_frame.unwrap();
        assert_eq!(state.video.frame, 0);
        drop(update(&mut state, Message::VideoFrameDue(deadline)));
        assert_eq!(state.video.frame, 1);
        drop(update(
            &mut state,
            Message::VideoFrameDue(deadline + VIDEO_FRAME_INTERVAL),
        ));
        assert_eq!(state.video.frame, 0);

        drop(select(&mut state, None));
        assert!(state.video.frames.is_empty());
        assert!(state.video.next_frame.is_none());
    }

    #[test]
    fn avatar_cache_drops_offscreen_results_and_refreshes_pinned_chats() {
        let (mut state, _) = boot(Adapter::fixture(), crate::config::ColorScheme::Light);
        state.authorization_state = Some(AuthorizationState::Ready);
        let mut chat = unread_chat(1);
        chat.avatar_file_id = Some(1);
        state.open_chat_id = Some(1);
        state.open_chat_summary = Some(chat.clone());
        state.chats.push(chat);
        let mut desired = (1..=30).collect::<Vec<_>>();
        assert_eq!(
            update(
                &mut state,
                Message::VisibleChatAvatarsChanged(desired.clone())
            )
            .units(),
            MEDIA_REQUEST_LIMIT
        );
        assert_eq!(state.avatars.wanted.len(), AVATAR_VISIBLE_LIMIT);
        let first = state
            .avatars
            .pending
            .iter()
            .find_map(|(&id, (_, source))| (*source == avatar_source(1)).then_some(id))
            .unwrap();

        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatAvatarChanged {
                chat_id: 1,
                file_id: Some(31),
            }),
        ));
        assert_eq!(state.chats[0].avatar_file_id, Some(31));
        assert_eq!(
            state.open_chat_summary.as_ref().unwrap().avatar_file_id,
            Some(31)
        );
        desired[0] = 31;
        drop(update(
            &mut state,
            Message::VisibleChatAvatarsChanged(desired),
        ));
        let image = || MediaPixels {
            width: 1,
            height: 1,
            rgba: std::sync::Arc::new(vec![255; 4]),
        };
        drop(finish_media_request(&mut state, first, Some(image())));
        assert!(!state.avatars.images.contains_key(&avatar_source(1)));
        let replacement = state
            .avatars
            .pending
            .iter()
            .find_map(|(&id, (_, source))| (*source == avatar_source(31)).then_some(id))
            .unwrap();
        drop(finish_media_request(&mut state, replacement, Some(image())));
        assert!(state.chat_avatar(&state.chats[0]).is_some());
        drop(update(
            &mut state,
            Message::VisibleChatAvatarsChanged(vec![2]),
        ));
        assert!(state.chat_avatar(&state.chats[0]).is_none());
    }

    #[test]
    fn media_previews_respect_viewport_limits_and_ignore_previous_chat_results() {
        let (mut state, _) = boot(Adapter::fixture(), crate::config::ColorScheme::Light);
        state.open_chat_id = Some(1);
        let sources: Vec<_> = (1..=20)
            .map(|id| MediaSource::Thumbnail {
                id,
                format: crate::domain::MediaFormat::Jpeg,
            })
            .collect();
        let task = update(
            &mut state,
            Message::VisibleMediaChanged {
                chat_id: 1,
                sources: sources.clone(),
            },
        );
        assert_eq!(task.units(), MEDIA_REQUEST_LIMIT);
        assert_eq!(state.media.wanted.len(), MEDIA_VISIBLE_LIMIT);
        let first_ids: Vec<_> = state.media.pending.keys().copied().collect();
        let pixels = MediaPixels {
            width: 1,
            height: 1,
            rgba: std::sync::Arc::new(vec![0, 0, 0, 255]),
        };
        drop(finish_media_request(
            &mut state,
            first_ids[0],
            Some(pixels.clone()),
        ));
        assert_eq!(state.media.images.len(), 1);
        assert_eq!(state.media.pending.len(), MEDIA_REQUEST_LIMIT);

        drop(update(&mut state, Message::OpenChat(2)));
        assert!(state.media.images.is_empty());
        drop(update(
            &mut state,
            Message::VisibleMediaChanged {
                chat_id: 2,
                sources,
            },
        ));
        drop(finish_media_request(&mut state, first_ids[1], Some(pixels)));
        assert!(state.media.images.is_empty());
        assert_eq!(state.media.pending.len(), MEDIA_REQUEST_LIMIT);
    }

    fn message(id: i64) -> ChatMessage {
        ChatMessage {
            id,
            date: 0,
            sender_name: "Anna".into(),
            sender_id: None,
            text: "first line\nsecond line".into(),
            links: Box::default(),
            text_runs: Box::default(),
            is_outgoing: false,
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

    fn reply(id: i64, original_chat_id: i64, original_message_id: i64) -> ChatMessage {
        let mut message = message(id);
        message.reply = Some(Box::new(MessageReply {
            chat_id: original_chat_id,
            message_id: original_message_id,
            quote: None,
            preview: None,
        }));
        message
    }

    #[test]
    fn history_window_evicts_both_edges_and_pins_an_active_reply() {
        let limit = HISTORY_CACHE_LIMIT as i64;
        let mut state = visual_fixture(
            crate::config::ColorScheme::Light,
            vec![unread_chat(10), unread_chat(11)],
            (51..=50 + limit).map(message).collect(),
        );
        state.reply_to = Some(50 + limit);
        state.has_older_messages = true;
        let viewport = |offset_y, remaining_y| {
            Message::HistoryScrolled(HistoryViewport {
                chat_id: 10,
                offset_y,
                remaining_y,
                height: 500.0,
                direction: Some(HistoryScrollDirection::Up),
            })
        };

        drop(update(&mut state, viewport(10.0, 5000.0)));
        let (request_id, edge) = state.history_request.unwrap();
        assert_eq!(edge, HistoryEdge::Older);
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::HistoryPageLoaded {
                request_id,
                messages: (1..=50).map(message).collect(),
                has_more: false,
            }),
        ));
        assert!(
            state
                .messages
                .iter()
                .map(|message| message.id)
                .eq(1..=limit)
        );
        assert_eq!(state.reply_message().unwrap().id, 50 + limit);
        assert!(state.has_newer_messages);

        insert_live_message(&mut state, message(limit + 51));
        assert_eq!(state.messages.len(), HISTORY_CACHE_LIMIT);
        drop(update(&mut state, viewport(5000.0, 10.0)));
        let (request_id, edge) = state.history_request.unwrap();
        assert_eq!(edge, HistoryEdge::Newer);
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::HistoryPageLoaded {
                request_id,
                messages: (limit + 1..=limit + 50).map(message).collect(),
                has_more: true,
            }),
        ));
        assert!(
            state
                .messages
                .iter()
                .map(|message| message.id)
                .eq(51..=limit + 50)
        );
        assert!(state.has_older_messages);
        assert!(state.history_pins.is_empty());

        drop(update(&mut state, Message::OpenChat(11)));
        assert!(state.messages.is_empty() && state.history_pins.is_empty());
        assert!(!state.has_newer_messages);
    }

    #[test]
    fn sending_from_an_evicted_history_reopens_the_latest_page() {
        let mut state = visual_fixture(
            crate::config::ColorScheme::Light,
            vec![unread_chat(10)],
            (1..=HISTORY_CACHE_LIMIT as i64).map(message).collect(),
        );
        state.has_newer_messages = true;
        state.history_highlight = Some((
            MessageAddress {
                chat_id: 10,
                message_id: 100,
            },
            Instant::now(),
        ));
        state.composer = text_editor::Content::with_text("Sent from older history");
        state.reply_to = Some(100);
        let revision = state.history_end_revision;
        drop(update(&mut state, Message::Submit));
        assert_eq!(state.history_end_revision, revision + 1);
        assert!(state.history_highlight.is_none());
        assert!(!state.has_newer_messages);
        assert_eq!(state.messages.len(), 1);
        assert_eq!(state.messages[0].text, "Sent from older history");
        let pending_id = state.messages[0].id;

        drop(visual_open_history(
            &mut state,
            10,
            (351..=400).map(message).collect(),
            true,
        ));
        assert!(
            state.messages[..50]
                .iter()
                .map(|entry| entry.id)
                .eq(351..=400)
        );
        assert_eq!(state.messages.last().unwrap().id, pending_id);
        assert!(!state.history_loading);
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::MessageSendRejected {
                chat_id: 10,
                message_id: pending_id,
                reason: crate::domain::SendFailure::Rejected,
            }),
        ));
        assert!(state.composer.text().is_empty());
        let rejected = state.messages.last().unwrap();
        assert_eq!(
            rejected.send_status,
            crate::domain::SendStatus::Failed(crate::domain::SendFailure::Rejected)
        );
        assert_eq!(rejected.reply.as_ref().unwrap().message_id, 100);
    }

    #[test]
    fn dialog_window_loads_evicted_pages_and_keeps_the_open_chat() {
        let ranked = |id: i64| {
            let mut chat = unread_chat(id);
            chat.position = 1000 - id;
            chat
        };
        let limit = CHAT_CACHE_LIMIT as i64;
        let mut state = visual_fixture(
            crate::config::ColorScheme::Light,
            (1..=limit).map(ranked).collect(),
            Vec::new(),
        );
        state.open_chat_summary = Some(ranked(1));
        state.chat_pages.started = true;
        state.chat_pages.next_offset = CHAT_CACHE_LIMIT;
        let viewport = |anchor, near_start, near_end| {
            Message::ChatsScrolled(ChatListViewport {
                anchor: Some(anchor),
                inset: 25.0,
                row_height: 60.0,
                near_start,
                near_end,
            })
        };
        drop(update(&mut state, viewport(limit - 4, false, true)));
        let (next, _) = state.chat_pages.pending.unwrap();
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatPageLoaded {
                request_id: next.request_id,
                offset: CHAT_CACHE_LIMIT,
                next_offset: CHAT_CACHE_LIMIT + CHAT_PAGE_SIZE,
                next_after: Some(limit + 50),
                has_more: true,
                chats: (limit + 1..=limit + 50).map(ranked).collect(),
            }),
        ));
        assert_eq!(state.chats.len(), CHAT_CACHE_LIMIT);
        assert_eq!(state.chats[0].id, 51);
        assert_eq!(state.chat(1).unwrap().id, 1);
        drop(update(&mut state, viewport(53, true, false)));
        let (previous, _) = state.chat_pages.pending.unwrap();
        assert_eq!(previous.anchor, Some(ChatPageAnchor::Before(51)));
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatPageLoaded {
                request_id: previous.request_id,
                offset: 0,
                next_offset: CHAT_PAGE_SIZE,
                next_after: Some(50),
                has_more: true,
                chats: (1..=50).map(ranked).collect(),
            }),
        ));
        assert_eq!(state.chat_pages.first_offset, 0);
        assert_eq!(state.chat_pages.next_offset, CHAT_CACHE_LIMIT);
        assert_eq!(state.chats.len(), CHAT_CACHE_LIMIT);
        assert_eq!(state.chats[0].id, 1);
    }

    #[test]
    fn main_list_fetches_next_page_on_scroll_and_preserves_rank_order() {
        let (mut state, _) = boot(Adapter::fixture(), crate::config::ColorScheme::Light);
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::AuthorizationChanged(
                AuthorizationState::Ready,
            )),
        ));
        let first = state.chat_pages.pending.unwrap().0;
        assert_eq!((first.offset, first.limit), (0, CHAT_PAGE_SIZE));
        let ranked = |id: i64| {
            let mut chat = unread_chat(id);
            chat.position = 200 - id;
            chat
        };
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatPageLoaded {
                request_id: first.request_id,
                offset: 0,
                next_offset: CHAT_PAGE_SIZE,
                next_after: Some(50),
                has_more: true,
                chats: (1..=50).rev().map(ranked).collect(),
            }),
        ));
        let scroll = |remaining_y| {
            Message::ChatsScrolled(ChatListViewport {
                anchor: Some(45),
                inset: 0.0,
                row_height: 60.0,
                near_start: false,
                near_end: remaining_y <= 300.0,
            })
        };
        drop(update(&mut state, scroll(500.0)));
        assert!(state.chat_pages.pending.is_none());
        drop(update(&mut state, scroll(299.0)));
        let next = state.chat_pages.pending.unwrap().0;
        assert_eq!(
            (next.offset, next.anchor),
            (CHAT_PAGE_SIZE, Some(ChatPageAnchor::After(50)))
        );
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatPageFailed {
                request_id: next.request_id,
                message: "Could not load chats.".into(),
            }),
        ));
        drop(update(&mut state, scroll(0.0)));
        assert!(state.chat_pages.pending.is_none());
        drop(update(&mut state, Message::RetryChatPage));
        let retry = state.chat_pages.pending.unwrap().0;
        assert_ne!(retry.request_id, next.request_id);
        assert_eq!(
            (retry.offset, retry.anchor),
            (CHAT_PAGE_SIZE, Some(ChatPageAnchor::After(50)))
        );

        let mut promoted = ranked(51);
        promoted.position = 250;
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatUpdated(ChatList::Main, promoted.clone())),
        ));
        assert_eq!(state.chats.len(), CHAT_PAGE_SIZE);
        assert_eq!(state.chats.first(), Some(&promoted));

        state.open_chat_id = Some(1);
        state.forward_selection = Some(ForwardSelection {
            message_id: 42,
            destination: None,
        });
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatPageLoaded {
                request_id: retry.request_id,
                offset: CHAT_PAGE_SIZE,
                next_offset: 52,
                next_after: Some(52),
                has_more: false,
                chats: vec![ranked(52), ranked(51), ranked(50)],
            }),
        ));
        assert!(
            state
                .chats
                .iter()
                .map(|chat| chat.id)
                .eq(std::iter::once(51).chain(1..=50).chain(std::iter::once(52)))
        );
        drop(update(&mut state, Message::SelectForwardDestination(52)));
        assert_eq!(state.forward_selection().unwrap().destination, Some(52));
        assert_eq!(state.open_chat_id(), Some(1));
        drop(update(&mut state, scroll(0.0)));
        assert!(state.chat_pages.pending.is_none());
    }

    #[test]
    fn switching_chats_discards_the_previous_history_page() {
        let mut state = visual_fixture(
            crate::config::ColorScheme::Light,
            vec![unread_chat(10), unread_chat(20)],
            vec![message(50)],
        );
        state.has_older_messages = true;
        let scroll = |chat_id| {
            Message::HistoryScrolled(HistoryViewport {
                chat_id,
                offset_y: 0.0,
                height: 300.0,
                remaining_y: 1_500.0,
                direction: None,
            })
        };
        drop(update(&mut state, scroll(10)));
        let (previous, _) = state.history_request.unwrap();

        drop(update(&mut state, Message::OpenChat(20)));
        drop(visual_open_history(&mut state, 20, vec![message(60)], true));
        drop(update(&mut state, scroll(10)));
        assert_eq!(state.history_request, None);
        drop(update(&mut state, scroll(20)));
        let current = state.history_request.unwrap();
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::HistoryPageLoaded {
                request_id: previous,
                messages: vec![message(40)],
                has_more: false,
            }),
        ));
        assert_eq!(state.history_request, Some(current));
        assert_eq!(state.messages, vec![message(60)]);
        assert!(state.has_older_messages);
    }

    #[test]
    fn older_history_prefetch_retries_on_input_and_ignores_stale_results() {
        let mut state = visual_fixture(
            crate::config::ColorScheme::Light,
            vec![unread_chat(10)],
            vec![message(50)],
        );
        state.has_older_messages = true;
        let scroll = |offset_y, direction| {
            Message::HistoryScrolled(HistoryViewport {
                chat_id: 10,
                offset_y,
                height: 300.0,
                remaining_y: 0.0,
                direction,
            })
        };
        let up = Some(HistoryScrollDirection::Up);
        drop(update(&mut state, scroll(450.0, up)));
        assert_eq!(state.history_request, None);
        drop(update(&mut state, scroll(0.0, None)));
        let first = state.history_request.unwrap();
        drop(update(&mut state, scroll(0.0, up)));
        assert_eq!(state.history_request, Some(first));
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::HistoryPageFailed {
                request_id: first.0,
                message: "Try again".into(),
            }),
        ));
        drop(update(&mut state, scroll(0.0, None)));
        drop(update(
            &mut state,
            scroll(0.0, Some(HistoryScrollDirection::Down)),
        ));
        assert_eq!(state.history_request, None);

        drop(update(&mut state, scroll(0.0, up)));
        let retry = state.history_request.unwrap();
        assert_ne!(first, retry);
        assert!(state.history_error().is_none());
        for request_id in [first, retry] {
            drop(update(
                &mut state,
                Message::BackendEvent(BackendEvent::HistoryPageLoaded {
                    request_id: request_id.0,
                    messages: vec![message(40)],
                    has_more: true,
                }),
            ));
            if request_id == first {
                assert_eq!(state.history_request, Some(retry));
                assert_eq!(state.messages.len(), 1);
            }
        }
        assert_eq!(state.messages.len(), 2);
        assert!(state.has_older_messages);
        assert!(state.history_error().is_none());
        drop(update(&mut state, scroll(0.0, None)));
        let next = state.history_request.unwrap();
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::HistoryPageLoaded {
                request_id: next.0,
                messages: vec![],
                has_more: false,
            }),
        ));
        drop(update(&mut state, scroll(0.0, up)));
        assert_eq!(state.history_request, None);
    }

    #[test]
    fn local_original_resolves_without_a_backend_request() {
        let mut messages = [message(1), reply(2, 10, 1)];
        assert!(collect_reply_lookups(&mut messages, 10, true).is_empty());

        let preview = messages[1]
            .reply
            .as_ref()
            .unwrap()
            .preview
            .as_ref()
            .unwrap();
        assert_eq!(preview.sender_name.as_deref(), Some("Anna"));
        assert_eq!(preview.text.as_ref(), "first line second line");
    }

    #[test]
    fn cross_chat_collision_requests_the_real_original_in_bounded_batches() {
        let mut messages = vec![message(1)];
        messages.extend((2..=7).map(|id| reply(id, 20, 1)));
        assert!(collect_reply_lookups(&mut messages, 10, false).is_empty());

        let batch = collect_reply_lookups(&mut messages, 10, true);
        assert_eq!(batch, [7, 6, 5, 4]);

        apply_reply_previews(&mut messages, batch.into_iter().map(|id| (id, None)));
        assert_eq!(collect_reply_lookups(&mut messages, 10, true), [3, 2]);
    }

    #[test]
    fn reply_keeps_its_quote_when_original_is_unavailable() {
        let mut messages = [reply(2, 10, 1), reply(3, 10, 1)];
        messages[0].reply.as_mut().unwrap().quote = Some("selected quote".into());

        apply_reply_previews(&mut messages, [(2, None), (3, None)]);

        let snippet = |index: usize| messages[index].reply.as_ref().unwrap().display_text();
        assert_eq!(snippet(0), "selected quote");
        assert_eq!(snippet(1), "Original message unavailable");
    }

    #[test]
    fn edit_updates_original_and_live_preview_but_preserves_quote() {
        let mut messages = [
            message(1),
            reply(2, 10, 1),
            reply(3, 10, 1),
            reply(4, 20, 1),
        ];
        messages[2].reply.as_mut().unwrap().quote = Some("original quote".into());
        collect_reply_lookups(&mut messages, 10, false);

        apply_message_content(
            &mut messages,
            Some(10),
            MessageAddress {
                chat_id: 10,
                message_id: 1,
            },
            MessageBody {
                text: "updated text".into(),
                text_runs: Box::default(),
                links: Box::default(),
                is_text: true,
                media: None,
            },
        );

        assert_eq!(messages[0].text, "updated text");
        assert_eq!(
            messages[1].reply.as_ref().unwrap().display_text(),
            "updated text"
        );
        assert_eq!(
            messages[2].reply.as_ref().unwrap().display_text(),
            "original quote"
        );
        assert!(messages[3].reply.as_ref().unwrap().preview.is_none());
    }

    #[test]
    fn deletion_updates_only_the_target_rows_and_reply_references() {
        let mut messages = vec![message(1), reply(2, 20, 1), reply(3, 10, 1)];
        apply_message_deletion(&mut messages, Some(10), 20, |id| id == 1);
        assert_eq!(messages.len(), 3);
        assert_eq!(
            messages[1].reply.as_ref().unwrap().display_text(),
            "Original message unavailable"
        );
        assert!(messages[2].reply.as_ref().unwrap().preview.is_none());

        apply_message_deletion(&mut messages, Some(10), 10, |id| id == 1);
        assert_eq!(
            messages
                .iter()
                .map(|message| message.id)
                .collect::<Vec<_>>(),
            [2, 3]
        );
        assert_eq!(
            messages[1].reply.as_ref().unwrap().display_text(),
            "Original message unavailable"
        );
    }

    #[test]
    fn a_chat_override_takes_precedence_over_a_muted_scope() {
        use crate::domain::NotificationScope;
        let mut chat = unread_chat(10);
        chat.notifications.scope = NotificationScope::Group;
        let mut state = visual_fixture(Default::default(), vec![chat], Vec::new());
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ScopeMuteChanged(
                NotificationScope::Group,
                MuteUntil::Forever,
            )),
        ));
        assert!(state.chat_is_muted(&state.chats[0]));
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatMuteChanged {
                chat_id: 10,
                mute: Some(MuteUntil::Unmuted),
            }),
        ));
        assert!(!state.chat_is_muted(&state.chats[0]));
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatMuteChanged {
                chat_id: 10,
                mute: None,
            }),
        ));
        assert!(state.chat_is_muted(&state.chats[0]));
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatMuteChanged {
                chat_id: 10,
                mute: Some(MuteUntil::Until(i64::from(current_unix_timestamp()) - 1)),
            }),
        ));
        assert!(!state.chat_is_muted(&state.chats[0]));
    }

    #[test]
    fn archived_chat_cannot_reappear_from_an_in_flight_main_page() {
        let original = unread_chat(10);
        let mut state = visual_fixture(Default::default(), vec![original.clone()], Vec::new());
        drop(request_chat_page(
            &mut state,
            0,
            1,
            None,
            ChatPageKind::Next,
        ));
        let main_request = state.chat_pages.pending.unwrap().0.request_id;
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatRemoved(ChatList::Main, 10)),
        ));
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatPageLoaded {
                request_id: main_request,
                offset: 0,
                next_offset: 1,
                next_after: Some(10),
                has_more: false,
                chats: vec![original.clone()],
            }),
        ));
        assert!(state.chats.is_empty());
        drop(update(
            &mut state,
            Message::SelectChatList(ChatList::Archive),
        ));
        let archive_request = state.chat_pages.pending.unwrap().0.request_id;
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatPageLoaded {
                request_id: archive_request,
                offset: 0,
                next_offset: 1,
                next_after: Some(10),
                has_more: false,
                chats: vec![ChatSummary {
                    is_archived: true,
                    ..original
                }],
            }),
        ));
        assert_eq!(state.chat_list, ChatList::Archive);
        assert_eq!(state.chats[0].id, 10);
        assert!(state.chats[0].is_archived);
    }

    #[test]
    fn jumping_to_an_unloaded_pin_locates_a_history_window() {
        let mut state = visual_fixture(Default::default(), vec![unread_chat(1)], vec![message(42)]);
        drop(update(&mut state, Message::JumpToPinned(7)));
        assert_eq!(
            state.history_location.unwrap().address,
            MessageAddress {
                chat_id: 1,
                message_id: 7
            }
        );
        assert!(state.history_loading);
    }

    #[test]
    fn rejected_chat_pin_does_not_change_the_active_list_order() {
        let mut state = visual_fixture(
            Default::default(),
            vec![unread_chat(2), unread_chat(1)],
            Vec::new(),
        );
        drop(update(&mut state, Message::OpenChatMenu(1, Point::ORIGIN)));
        drop(update(&mut state, Message::ToggleChatPin));
        let (chat_id, request_id) = state.chat_action.unwrap();
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatActionFinished {
                chat_id,
                request_id,
                result: Err("Pin limit reached."),
            }),
        ));
        assert_eq!(
            state.chats.iter().map(|chat| chat.id).collect::<Vec<_>>(),
            [2, 1]
        );
        assert!(!state.chats[1].is_pinned);
        assert_eq!(state.chat_action_error(), Some("Pin limit reached."));
    }

    #[test]
    fn a_late_profile_response_does_not_replace_the_current_chat_profile() {
        let chats = vec![unread_chat(10), unread_chat(11)];
        let mut state = visual_fixture(Default::default(), chats, Vec::new());
        drop(update(&mut state, Message::OpenPeerPanel(10)));
        let first = state.peer_panel.as_ref().unwrap().request_id;
        drop(update(&mut state, Message::OpenChat(11)));
        drop(update(&mut state, Message::OpenPeerPanel(11)));
        let current = state.peer_panel.as_ref().unwrap().request_id;
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::PeerDetailsLoaded {
                address: 10,
                request_id: first,
                result: Err("Late profile"),
            }),
        ));
        assert_eq!(state.peer_panel.as_ref().unwrap().request_id, current);
        assert!(state.peer_panel.as_ref().unwrap().data.is_none());
    }

    #[test]
    fn rejected_reaction_keeps_the_latest_confirmed_count() {
        let address = MessageAddress {
            chat_id: 1,
            message_id: 42,
        };
        let mut state = visual_fixture(Default::default(), vec![unread_chat(1)], vec![message(42)]);
        let kind = ReactionKind::Emoji("👍".into());
        let confirmed = crate::domain::MessageReaction {
            kind: kind.clone(),
            count: 2,
            chosen: true,
        };
        state.messages[0].reactions = Box::new([confirmed.clone()]);
        drop(update(&mut state, Message::ToggleReaction(address, kind)));
        let request_id = state.pending_reaction.as_ref().unwrap().request_id;
        assert_eq!(state.messages[0].reactions[..], [confirmed.clone()]);
        let external = crate::domain::MessageReaction {
            count: 3,
            ..confirmed
        };
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::MessageReactionsChanged {
                address,
                reactions: Box::new([external.clone()]),
            }),
        ));
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ReactionFinished {
                request_id,
                result: Err("Rejected".into()),
            }),
        ));
        assert_eq!(state.messages[0].reactions[..], [external]);
        assert_eq!(state.reaction_error(), Some("Rejected"));
    }

    fn conversation_with_own_message(actions: MessageActions) -> State {
        let (mut state, _) = boot(Adapter::fixture(), Default::default());
        state.open_chat_id = Some(10);
        let mut own = message(1);
        own.is_outgoing = true;
        state.messages.push(own);
        let _ = update(
            &mut state,
            Message::OpenMessageMenu {
                chat_id: 10,
                message_id: 1,
                position: Point::ORIGIN,
            },
        );
        let request_id = state.message_menu().unwrap().request_id.unwrap();
        let _ = update(
            &mut state,
            Message::BackendEvent(BackendEvent::MessageActionsLoaded {
                request_id,
                result: Ok(actions),
            }),
        );
        state
    }

    #[test]
    fn rejected_edit_keeps_its_text_and_cancel_restores_the_draft() {
        let mut state = conversation_with_own_message(MessageActions {
            can_edit: true,
            ..MessageActions::default()
        });
        state.composer = text_editor::Content::with_text("unsent draft");
        let _ = update(&mut state, Message::StartEdit(1));
        assert_eq!(state.composer.text(), state.messages[0].text);

        state.composer = text_editor::Content::with_text("edited text");
        let history_end_revision = state.history_end_revision();
        let _ = update(&mut state, Message::Submit);
        assert_eq!(state.history_end_revision(), history_end_revision);
        let request_id = state.pending_mutation.as_ref().unwrap().request_id;
        let _ = update(
            &mut state,
            Message::BackendEvent(BackendEvent::MessageMutationFinished {
                request_id,
                result: Err("edit rejected".into()),
            }),
        );
        assert_eq!(state.composer.text(), "edited text");
        assert_eq!(state.message_action_error(), Some("edit rejected"));

        let _ = update(&mut state, Message::CancelEdit);
        assert_eq!(state.composer.text(), "unsent draft");
        assert!(!state.is_editing());
    }

    #[test]
    fn deletion_requires_confirmation_for_a_permitted_scope() {
        let mut state = conversation_with_own_message(MessageActions {
            can_delete_for_self: true,
            ..MessageActions::default()
        });
        let _ = update(&mut state, Message::ConfirmDelete(DeleteScope::ForSelf));
        assert!(!state.mutation_pending());

        let _ = update(&mut state, Message::ShowDeleteConfirmation(1));
        assert!(state.delete_confirmation().is_some());
        let _ = update(&mut state, Message::ConfirmDelete(DeleteScope::ForEveryone));
        assert!(!state.mutation_pending());
        let _ = update(&mut state, Message::ConfirmDelete(DeleteScope::ForSelf));
        assert!(state.mutation_pending());
        assert_eq!(state.messages.len(), 1);

        let _ = update(
            &mut state,
            Message::BackendEvent(BackendEvent::MessagesDeleted {
                chat_id: 10,
                message_ids: vec![1],
            }),
        );
        assert!(state.messages.is_empty());
        assert!(state.delete_confirmation().is_none());
    }

    fn unread_chat(id: i64) -> ChatSummary {
        ChatSummary {
            id,
            is_saved_messages: false,
            kind: crate::domain::ChatKind::Private,
            title: "Chat".into(),
            avatar_file_id: None,
            last_message_id: Some(5),
            last_message_date: Some(60),
            last_message_is_outgoing: false,
            last_message_preview: "latest".into(),
            unread_count: 4,
            last_read_inbox_message_id: 1,
            last_read_outbox_message_id: Some(0),
            position: 1,
            is_pinned: false,
            is_archived: false,
            notifications: Default::default(),
            can_receive_forwards: true,
        }
    }

    fn unread_conversation() -> State {
        let (mut state, _) = boot(Adapter::fixture(), Default::default());
        state.authorization_state = Some(AuthorizationState::Ready);
        state.open_chat_id = Some(10);
        state.chats.push(unread_chat(10));
        state.messages = (2..=5).map(message).collect();
        state
    }

    fn viewed(state: &mut State, chat_id: i64, message_id: i64) {
        let _ = update(
            state,
            Message::HistoryReadBoundary(MessageAddress {
                chat_id,
                message_id,
            }),
        );
    }

    fn finish_read(state: &mut State, accepted: bool) {
        let request_id = state.read_in_flight.as_ref().unwrap().request_id;
        let _ = update(
            state,
            Message::BackendEvent(BackendEvent::ReadReceiptFinished {
                request_id,
                accepted,
            }),
        );
    }

    #[test]
    fn active_chat_coalesces_viewed_boundaries_without_guessing_unread_count() {
        let mut state = unread_conversation();
        let _ = update(&mut state, Message::WindowFocusChanged(true));

        viewed(&mut state, 10, 2);
        viewed(&mut state, 10, 2);
        viewed(&mut state, 10, 3);
        viewed(&mut state, 10, 5);
        assert_eq!(state.read_in_flight.as_ref().unwrap().address.message_id, 2);
        finish_read(&mut state, true);
        assert_eq!(state.read_in_flight.as_ref().unwrap().address.message_id, 5);

        finish_read(&mut state, true);
        viewed(&mut state, 10, 5);
        assert!(state.read_in_flight.is_none());
        assert_eq!(state.chats[0].unread_count, 4);

        let _ = update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatInboxRead {
                chat_id: 10,
                last_read_message_id: 5,
                unread_count: 0,
            }),
        );
        let _ = update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatInboxRead {
                chat_id: 10,
                last_read_message_id: 2,
                unread_count: 3,
            }),
        );
        assert_eq!(state.chats[0].unread_count, 0);
        assert_eq!(state.chats[0].last_read_inbox_message_id, 5);
    }

    #[test]
    fn switching_folders_keeps_the_conversation_and_rejects_stale_list_events() {
        let mut state = visual_fixture(Default::default(), vec![unread_chat(10)], vec![message(4)]);
        drop(request_next_chat_page(&mut state));
        let old_request_id = state.chat_pages.pending.unwrap().0.request_id;
        let folder = ChatList::Folder(2);
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatFoldersUpdated(vec![ChatFolder {
                list: folder,
                title: "Work".into(),
            }])),
        ));
        drop(update(&mut state, Message::SelectChatList(folder)));
        let current_query = state.chat_pages.pending.unwrap().0;
        assert_eq!(current_query.list, folder);
        assert!(state.chats.is_empty());
        assert!(state.chat(10).is_some());
        assert_eq!(state.messages[0].id, 4);

        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatUpdated(ChatList::Main, unread_chat(9))),
        ));
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatPageLoaded {
                request_id: old_request_id,
                offset: 0,
                next_offset: 1,
                next_after: Some(9),
                has_more: false,
                chats: vec![unread_chat(9)],
            }),
        ));
        assert!(state.chats.is_empty());

        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatFoldersUpdated(vec![])),
        ));
        assert_eq!(state.chat_list, ChatList::Main);
        assert_eq!(state.chat_pages.pending.unwrap().0.list, ChatList::Main);
        assert_eq!(state.open_chat_id, Some(10));
    }

    #[test]
    fn search_discards_old_results_and_opens_the_selected_history_window() {
        let mut state =
            visual_fixture(Default::default(), vec![unread_chat(10)], vec![message(99)]);
        drop(update(
            &mut state,
            Message::OpenSearch(SearchScope::Chat(10)),
        ));
        drop(update(&mut state, Message::SearchChanged("older".into())));
        drop(update(&mut state, Message::SubmitSearch));
        let request_id = state.search.as_ref().unwrap().pending.as_ref().unwrap().0;
        drop(update(
            &mut state,
            Message::SearchChanged("new query".into()),
        ));
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::SearchFinished {
                request_id,
                result: Err("stale failure"),
            }),
        ));
        assert!(state.search.as_ref().unwrap().error.is_none());

        drop(update(
            &mut state,
            Message::OpenSearchHit {
                chat_id: 10,
                message_id: Some(12),
            },
        ));
        let request = state.history_location.unwrap();
        let revision = state.history_end_revision;
        assert_eq!(request.address.message_id, 12);
        assert!(state.search.is_none());
        drop(update(
            &mut state,
            Message::BackendEvent(BackendEvent::LocatedHistory {
                request,
                result: Ok(HistoryWindow {
                    messages: vec![message(11), message(12)],
                    has_older: true,
                    has_newer: true,
                }),
            }),
        ));
        assert_eq!(
            state
                .messages
                .iter()
                .map(|message| message.id)
                .collect::<Vec<_>>(),
            vec![11, 12]
        );
        assert!(state.has_newer_messages);
        assert_eq!(state.history_end_revision, revision + 1);
    }

    #[test]
    fn notifications_require_an_unread_incoming_message_in_an_unmuted_chat() {
        let address = MessageAddress {
            chat_id: 10,
            message_id: 42,
        };
        assert!(should_notify(true, false, address, 41, false, Some(10)));
        assert!(should_notify(true, false, address, 41, true, Some(11)));
        assert!(!should_notify(true, false, address, 41, true, Some(10)));
        assert!(!should_notify(true, false, address, 42, false, None));
        assert!(!should_notify(false, false, address, 41, false, None));
        assert!(!should_notify(true, true, address, 41, false, None));
    }

    #[test]
    fn background_window_and_stale_chat_geometry_do_not_mark_messages() {
        let mut state = unread_conversation();
        viewed(&mut state, 10, 5);
        assert!(state.read_in_flight.is_none());

        let _ = update(&mut state, Message::WindowFocusChanged(true));
        viewed(&mut state, 10, 2);
        viewed(&mut state, 10, 5);
        let _ = update(&mut state, Message::WindowFocusChanged(false));
        finish_read(&mut state, true);
        assert!(state.read_in_flight.is_none());

        let _ = update(&mut state, Message::WindowFocusChanged(true));
        let _ = update(&mut state, Message::OpenChat(20));
        viewed(&mut state, 10, 5);
        assert!(state.read_in_flight.is_none());
    }

    #[test]
    fn failed_receipt_waits_for_a_fresh_focus_or_newer_message() {
        let mut state = unread_conversation();
        let _ = update(&mut state, Message::WindowFocusChanged(true));
        viewed(&mut state, 10, 5);
        finish_read(&mut state, false);
        viewed(&mut state, 10, 5);
        assert!(state.read_in_flight.is_none());

        let _ = update(&mut state, Message::WindowFocusChanged(false));
        let _ = update(&mut state, Message::WindowFocusChanged(true));
        viewed(&mut state, 10, 5);
        assert!(state.read_in_flight.is_some());
    }

    #[test]
    fn outbox_read_boundary_advances_only_for_the_reported_chat() {
        let mut state = unread_conversation();
        let mut unsupported = unread_chat(20);
        unsupported.last_read_outbox_message_id = None;
        state.chats.push(unsupported);
        for (chat_id, last_read_message_id) in [(10, 4), (10, 2), (20, 5)] {
            let _ = update(
                &mut state,
                Message::BackendEvent(BackendEvent::ChatOutboxRead {
                    chat_id,
                    last_read_message_id,
                }),
            );
        }
        let _ = update(
            &mut state,
            Message::BackendEvent(BackendEvent::ChatUpdated(ChatList::Main, unread_chat(10))),
        );

        let private_chat = state.chats.iter().find(|chat| chat.id == 10).unwrap();
        assert_eq!(private_chat.last_read_outbox_message_id, Some(4));
        assert_eq!(private_chat.unread_count, 4);
        let unsupported = state.chats.iter().find(|chat| chat.id == 20).unwrap();
        assert_eq!(unsupported.last_read_outbox_message_id, None);
    }

    #[test]
    fn live_content_updates_replace_styles_even_when_text_is_unchanged() {
        let (mut state, _) = boot(Adapter::fixture(), Default::default());
        state.open_chat_id = Some(10);
        let mut original = message(1);
        original.text = "unchanged".into();
        original.text_runs = Box::new([TextRun {
            end: 9,
            style: TextStyle::BOLD,
        }]);
        state.messages.push(original);

        let updates: [Box<[TextRun]>; 2] = [
            Box::new([TextRun {
                end: 9,
                style: TextStyle::ITALIC,
            }]),
            Box::default(),
        ];
        for text_runs in updates {
            let _ = update(
                &mut state,
                Message::BackendEvent(BackendEvent::MessageContentChanged {
                    address: MessageAddress {
                        chat_id: 10,
                        message_id: 1,
                    },
                    body: MessageBody {
                        text: "unchanged".into(),
                        text_runs: text_runs.clone(),
                        links: Box::default(),
                        is_text: true,
                        media: None,
                    },
                }),
            );
            assert_eq!(state.messages[0].text_runs, text_runs);
            assert_eq!(state.messages[0].text, "unchanged");
        }
    }

    #[test]
    fn revealing_a_spoiler_keeps_previews_masked_and_an_edit_hides_it_again() {
        let (mut state, _) = boot(Adapter::fixture(), Default::default());
        state.open_chat_id = Some(10);
        let mut chat = unread_chat(10);
        chat.last_message_id = Some(1);
        state.chats.push(chat);
        state.messages = vec![message(1), reply(2, 10, 1)];
        let runs = || {
            Box::<[TextRun]>::from([
                TextRun {
                    end: 5,
                    style: TextStyle::default(),
                },
                TextRun {
                    end: 8,
                    style: TextStyle::SPOILER,
                },
            ])
        };
        let address = MessageAddress {
            chat_id: 10,
            message_id: 1,
        };
        let change = |text: &str| {
            Message::BackendEvent(BackendEvent::MessageContentChanged {
                address,
                body: MessageBody {
                    text: text.into(),
                    text_runs: runs(),
                    links: Box::default(),
                    is_text: true,
                    media: None,
                },
            })
        };
        let _ = update(&mut state, change("hint one"));
        let _ = update(
            &mut state,
            Message::RevealSpoilers(MessageAddress {
                chat_id: 20,
                ..address
            }),
        );
        assert!(!state.messages[0].spoilers_revealed);

        let _ = update(&mut state, Message::RevealSpoilers(address));
        assert!(state.messages[0].spoilers_revealed);
        assert_eq!(state.chats[0].last_message_preview, "hint •••");
        assert_eq!(
            state.messages[1].reply.as_ref().unwrap().display_text(),
            "hint •••"
        );
        assert_eq!(
            MessagePreview::message_snippet(&state.messages[0].text, &state.messages[0].text_runs)
                .as_ref(),
            "hint •••"
        );

        let _ = update(&mut state, change("hint two"));
        assert!(!state.messages[0].spoilers_revealed);
        assert_eq!(state.messages[0].text, "hint two");
        assert_eq!(state.chats[0].last_message_preview, "hint •••");
        let _ = update(&mut state, Message::RevealSpoilers(address));
        let _ = update(&mut state, Message::OpenChat(20));
        assert!(state.messages.is_empty());
    }
}
