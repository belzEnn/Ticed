//! TDLib client lifecycle and bounded event delivery.

use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    io::{self, BufRead, BufReader, Cursor, Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use base64::prelude::*;
use iced::{Subscription, futures::SinkExt, stream};
use thiserror::Error;
use tokio::{
    sync::{Mutex, mpsc, oneshot, watch},
    task::JoinSet,
};
use tracing::{error, info, warn};

use crate::domain::{
    AuthorizationState, BackendEvent, ChatAction, ChatFolder, ChatList, ChatMessage,
    ChatPageAnchor, ChatPageQuery, ConversationTarget, DeleteScope, DownloadProgress, HistoryEdge,
    HistoryLocation, HistoryWindow, LocalAttachment, MAX_PENDING_SENDS, MEDIA_MAX_EDGE,
    MEDIA_MAX_FILE_BYTES, MediaFormat, MediaPixels, MediaSource, MediaViewProgress,
    MediaViewSource, MessageAction, MessageAddress, OutgoingMessage, SearchCursor, SearchPage,
    SearchRequest, SearchScope, SendPermissions, VIDEO_PREVIEW_FPS, VIDEO_PREVIEW_PREFIX_BYTES,
    VIDEO_PREVIEW_THUMBNAIL_BYTES, VIEW_PHOTO_MAX_BYTES, VIEW_PHOTO_MAX_EDGE, VideoControls,
    VideoPreviewSource, VideoUpdate,
};

use super::{mapping, player};

static NEXT_SUBSCRIPTION_ID: AtomicU64 = AtomicU64::new(1);
const EVENT_CHANNEL_CAPACITY: usize = 64;
const UPDATE_CHANNEL_CAPACITY: usize = 64;
const COMMAND_CHANNEL_CAPACITY: usize = 8;
const INITIALIZATION_TIMEOUT: Duration = Duration::from_secs(10);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);
const CHAT_PAGE_TIMEOUT: Duration = Duration::from_secs(15);
const CHAT_HISTORY_LIMIT: usize = 50;
const SENDER_NAME_CACHE_LIMIT: usize = 2 * CHAT_HISTORY_LIMIT;
const NOTIFICATION_LOOKUP_LIMIT: usize = 12;
const NOTIFICATION_LOOKUP_TIMEOUT: Duration = Duration::from_secs(3);
const HISTORY_TIMEOUT: Duration = Duration::from_secs(15);
const MEDIA_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(8);
const VIDEO_PREVIEW_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(5);
const VIDEO_PREVIEW_DECODE_TIMEOUT: Duration = Duration::from_secs(4);
const VIDEO_PREVIEW_FRAMES: usize = 3 * VIDEO_PREVIEW_FPS as usize;
const VIDEO_PREVIEW_EDGE: u32 = 192;
const REPLY_LOOKUP_TIMEOUT: Duration = Duration::from_secs(3);

/// Errors raised while starting the TDLib adapter.
#[derive(Debug, Error)]
pub(crate) enum AdapterError {
    #[error("could not start TDLib worker thread: {0}")]
    Thread(#[from] std::io::Error),
    #[error("could not create TDLib worker runtime: {0}")]
    Runtime(std::io::Error),
}

/// Errors returned when sending a command to the backend worker.
#[derive(Debug, Clone, Copy, Error)]
pub(crate) enum AdapterCommandError {
    #[error("TDLib worker has stopped")]
    WorkerStopped,
    #[error("TDLib did not finish closing in time")]
    ShutdownTimedOut,
}

type ShutdownReply = oneshot::Sender<Result<(), AdapterCommandError>>;

/// Handle used by the application to control TDLib and subscribe to its events.
#[derive(Clone)]
pub(crate) struct Adapter {
    commands: mpsc::Sender<BackendCommand>,
    events: SubscriptionSource,
    shutdown: Option<mpsc::Sender<ShutdownReply>>,
}

enum BackendCommand {
    Initialize,
    LogOut,
    SubmitPhone(String),
    SubmitCode(String),
    SubmitPassword(String),
    OpenChat {
        chat_id: i64,
        request_id: u64,
        location: Option<HistoryLocation>,
    },
    ResolveLink {
        request_id: u64,
        url: Box<str>,
        cancel: watch::Receiver<()>,
    },
    Search {
        request: SearchRequest,
        cancel: watch::Receiver<()>,
    },
    LoadChatPage(ChatPageQuery),
    MuteDeadline {
        deadline: i64,
        cancel: watch::Receiver<()>,
    },
    LoadPinned {
        chat_id: i64,
        request_id: u64,
        from: Option<i64>,
    },
    ChatAction {
        chat_id: i64,
        request_id: u64,
        action: ChatAction,
    },
    LoadStickerPacks(u64),
    LoadPeerDetails {
        chat_id: i64,
        request_id: u64,
    },
    LoadGroupMembers {
        chat_id: i64,
        offset: i32,
        request_id: u64,
    },
    LoadStickerPack {
        set_id: i64,
        request_id: u64,
    },
    LoadMediaPreview {
        chat_id: Option<i64>,
        request_id: u64,
        source: MediaSource,
    },
    LoadVideoPreview {
        chat_id: i64,
        request_id: u64,
        source: VideoPreviewSource,
        cancel: watch::Receiver<()>,
    },
    OpenMedia {
        address: MessageAddress,
        request_id: u64,
        source: MediaViewSource,
        controls: watch::Receiver<VideoControls>,
        frames: Option<watch::Sender<VideoUpdate>>,
    },
    DownloadDocument {
        request_id: u64,
        address: MessageAddress,
        file_id: i32,
        cancel: watch::Receiver<()>,
    },
    MarkRead {
        address: MessageAddress,
        request_id: u64,
    },
    LoadHistoryPage {
        chat_id: i64,
        boundary: i64,
        edge: HistoryEdge,
        request_id: u64,
    },
    SendMessages {
        chat_id: i64,
        messages: Vec<OutgoingMessage>,
        reply_to: Option<i64>,
    },
    ReadDraft {
        chat_id: i64,
        request: u64,
    },
    SyncDraft {
        chat_id: i64,
        revision: u64,
        text: String,
    },
    ResolveReplies {
        chat_id: i64,
        message_ids: Vec<i64>,
    },
    MessageAction {
        address: MessageAddress,
        request_id: u64,
        action: MessageAction,
    },
    Forward {
        from_chat_id: i64,
        message_id: i64,
        to_chat_id: i64,
    },
}

struct SubscriptionSource {
    id: u64,
    receiver: Arc<Mutex<mpsc::Receiver<BackendEvent>>>,
}

impl Clone for SubscriptionSource {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            receiver: Arc::clone(&self.receiver),
        }
    }
}

impl Hash for SubscriptionSource {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl Adapter {
    /// Creates a TDLib client and starts its dedicated update receiver.
    pub(crate) fn new(
        use_test_dc: bool,
        credentials: Option<(i32, String)>,
        data_dir: PathBuf,
    ) -> Result<Self, AdapterError> {
        let (command_sender, command_receiver) = mpsc::channel(COMMAND_CHANNEL_CAPACITY);
        let (event_sender, event_receiver) = mpsc::channel(EVENT_CHANNEL_CAPACITY);
        let (shutdown, mut shutdown_requests) = mpsc::channel::<ShutdownReply>(1);
        let (runtime_result_sender, runtime_result_receiver) = std::sync::mpsc::sync_channel(1);

        thread::Builder::new()
            .name("tdlib-supervisor".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_time()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = runtime_result_sender.send(Err(error));
                        return;
                    }
                };

                let client_id = tdlib_rs::create_client();
                let (update_sender, mut update_receiver) = mpsc::channel(UPDATE_CHANNEL_CAPACITY);
                let (overflow_sender, overflow_receiver) = mpsc::channel(1);
                let (closed_sender, mut closed_receiver) = watch::channel(None);
                let (folder_sender, folder_receiver) = watch::channel(None);
                let receiver_running = Arc::new(AtomicBool::new(true));
                let receiver_running_task = Arc::clone(&receiver_running);
                let receive_thread =
                    thread::Builder::new()
                        .name("tdlib-receive".into())
                        .spawn(move || {
                            receive_updates(
                                client_id,
                                update_sender,
                                overflow_sender,
                                receiver_running_task,
                                closed_sender,
                                folder_sender,
                            )
                        });

                let receive_thread = match receive_thread {
                    Ok(handle) => handle,
                    Err(error) => {
                        let _ = runtime_result_sender.send(Err(error));
                        return;
                    }
                };

                let _ = runtime_result_sender.send(Ok(()));
                let (reply, result) = runtime.block_on(async {
                    let mut active_client_id = client_id;
                    let mut staged_uploads = HashMap::new();
                    // Closing the window can interrupt an outstanding network
                    // request or a stalled event consumer.
                    let reply = tokio::select! {
                        biased;
                        request = shutdown_requests.recv() => request,
                        () = run_supervisor(
                            &mut active_client_id,
                            &mut staged_uploads,
                            use_test_dc,
                            credentials,
                            data_dir,
                            command_receiver,
                            &mut update_receiver,
                            overflow_receiver,
                            folder_receiver,
                            event_sender,
                        ) => None,
                    };
                    let result = close_tdlib(active_client_id, &mut closed_receiver).await;
                    drop(staged_uploads);
                    (reply, result)
                });
                receiver_running.store(false, Ordering::Release);
                if receive_thread.join().is_err() {
                    error!("TDLib update receiver thread stopped unexpectedly");
                }
                if let Some(reply) = reply {
                    let _ = reply.send(result);
                }
            })?;

        runtime_result_receiver
            .recv()
            .map_err(|error| AdapterError::Runtime(std::io::Error::other(error)))??;

        Ok(Self {
            commands: command_sender,
            shutdown: Some(shutdown),
            events: SubscriptionSource {
                id: NEXT_SUBSCRIPTION_ID.fetch_add(1, Ordering::Relaxed),
                receiver: Arc::new(Mutex::new(event_receiver)),
            },
        })
    }

    #[cfg(any(test, feature = "native-perf"))]
    pub(crate) fn fixture() -> Self {
        let (commands, _) = mpsc::channel(1);
        let (_, events) = mpsc::channel(1);
        Self {
            commands,
            shutdown: None,
            events: SubscriptionSource {
                id: NEXT_SUBSCRIPTION_ID.fetch_add(1, Ordering::Relaxed),
                receiver: Arc::new(Mutex::new(events)),
            },
        }
    }

    /// Flushes TDLib databases and shuts down the worker while preserving the session.
    pub(crate) async fn shutdown(&self) -> Result<(), AdapterCommandError> {
        let Some(shutdown) = &self.shutdown else {
            return Ok(());
        };
        let (reply, result) = oneshot::channel();
        shutdown
            .send(reply)
            .await
            .map_err(|_| AdapterCommandError::WorkerStopped)?;
        result
            .await
            .map_err(|_| AdapterCommandError::WorkerStopped)?
    }

    /// Starts TDLib authorization and sets its internal log verbosity.
    pub(crate) async fn initialize(&self) -> Result<(), AdapterCommandError> {
        self.commands
            .send(BackendCommand::Initialize)
            .await
            .map_err(|_| AdapterCommandError::WorkerStopped)
    }

    /// Requests a proper Telegram logout; TDLib reports completion as `Closed`.
    pub(crate) async fn log_out(&self) -> Result<(), AdapterCommandError> {
        self.commands
            .send(BackendCommand::LogOut)
            .await
            .map_err(|_| AdapterCommandError::WorkerStopped)
    }

    /// Sends a phone number to TDLib without exposing backend types to the app.
    pub(crate) async fn submit_phone(&self, phone: String) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::SubmitPhone(phone)).await
    }

    /// Sends a login code to TDLib without exposing backend types to the app.
    pub(crate) async fn submit_code(&self, code: String) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::SubmitCode(code)).await
    }

    /// Sends a 2FA password to TDLib without exposing backend types to the app.
    pub(crate) async fn submit_password(
        &self,
        password: String,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::SubmitPassword(password))
            .await
    }

    /// Loads the requested range of main-list chat summaries.
    pub(crate) async fn load_chat_page(
        &self,
        query: ChatPageQuery,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::LoadChatPage(query)).await
    }

    /// Opens a chat in TDLib and requests its latest messages.
    pub(crate) async fn open_chat(
        &self,
        chat_id: i64,
        request_id: u64,
        location: Option<HistoryLocation>,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::OpenChat {
            chat_id,
            request_id,
            location,
        })
        .await
    }

    /// Resolves an in-app Telegram URL without invoking a browser.
    pub(crate) async fn resolve_link(
        &self,
        request_id: u64,
        url: Box<str>,
        cancel: watch::Receiver<()>,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::ResolveLink {
            request_id,
            url,
            cancel,
        })
        .await
    }

    /// Queues a bounded search page, discardable when the query changes.
    pub(crate) async fn search(
        &self,
        request: SearchRequest,
        cancel: watch::Receiver<()>,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::Search { request, cancel })
            .await
    }

    /// Reports the most recent incoming message viewed in the open chat.
    pub(crate) async fn mark_read(
        &self,
        address: MessageAddress,
        request_id: u64,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::MarkRead {
            address,
            request_id,
        })
        .await
    }

    /// Fetches another page of the active chat on either side of its window.
    pub(crate) async fn load_history_page(
        &self,
        chat_id: i64,
        boundary: i64,
        edge: HistoryEdge,
        request_id: u64,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::LoadHistoryPage {
            chat_id,
            boundary,
            edge,
            request_id,
        })
        .await
    }

    /// Queues messages with an optional reply to a message in the same chat.
    pub(crate) async fn send_messages(
        &self,
        chat_id: i64,
        messages: Vec<OutgoingMessage>,
        reply_to: Option<i64>,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::SendMessages {
            chat_id,
            messages,
            reply_to,
        })
        .await
    }

    pub(crate) async fn read_draft(
        &self,
        chat_id: i64,
        request: u64,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::ReadDraft { chat_id, request })
            .await
    }

    pub(crate) async fn sync_draft(
        &self,
        chat_id: i64,
        revision: u64,
        text: String,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::SyncDraft {
            chat_id,
            revision,
            text,
        })
        .await
    }

    pub(crate) async fn schedule_mute_deadline(
        &self,
        deadline: i64,
        cancel: watch::Receiver<()>,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::MuteDeadline { deadline, cancel })
            .await
    }

    pub(crate) async fn load_pinned(
        &self,
        chat_id: i64,
        request_id: u64,
        from: Option<i64>,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::LoadPinned {
            chat_id,
            request_id,
            from,
        })
        .await
    }

    pub(crate) async fn chat_action(
        &self,
        chat_id: i64,
        request_id: u64,
        action: ChatAction,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::ChatAction {
            chat_id,
            request_id,
            action,
        })
        .await
    }

    pub(crate) async fn load_peer_details(
        &self,
        chat_id: i64,
        request_id: u64,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::LoadPeerDetails {
            chat_id,
            request_id,
        })
        .await
    }

    pub(crate) async fn load_group_members(
        &self,
        chat_id: i64,
        offset: i32,
        request_id: u64,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::LoadGroupMembers {
            chat_id,
            offset,
            request_id,
        })
        .await
    }

    pub(crate) async fn load_sticker_packs(
        &self,
        request_id: u64,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::LoadStickerPacks(request_id))
            .await
    }

    pub(crate) async fn load_sticker_pack(
        &self,
        set_id: i64,
        request_id: u64,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::LoadStickerPack { set_id, request_id })
            .await
    }

    pub(crate) fn record_voice(
        control: watch::Receiver<bool>,
        finished: oneshot::Sender<()>,
    ) -> impl iced::futures::Stream<Item = crate::domain::VoiceCapture> + Send + 'static {
        stream::channel(
            4,
            move |mut events: iced::futures::channel::mpsc::Sender<_>| async move {
                let output = events.clone();
                let (reply, result) = oneshot::channel();
                let worker =
                    thread::Builder::new()
                        .name("voice-recorder".into())
                        .spawn(move || {
                            let result = super::recorder::capture(control, output);
                            let _ = finished.send(());
                            let _ = reply.send(result);
                        });
                let result = if worker.is_ok() {
                    result
                        .await
                        .unwrap_or(Err("The recorder stopped unexpectedly."))
                } else {
                    Err("Couldn't start the microphone recorder.")
                };
                let _ = events
                    .send(crate::domain::VoiceCapture::Finished(result))
                    .await;
            },
        )
    }

    pub(crate) async fn preview_voice(
        clip: crate::domain::VoiceClip,
        cancel: watch::Receiver<()>,
        finished: oneshot::Sender<()>,
    ) -> Result<(), &'static str> {
        let (reply, result) = oneshot::channel();
        thread::Builder::new()
            .name("voice-preview".into())
            .spawn(move || {
                let preview = (|| {
                    let executable =
                        executable_on_path("mpv").ok_or("Install mpv to listen to a recording.")?;
                    if cancel.has_changed().is_err() {
                        return Ok(());
                    }
                    let mut child = start_voice_player(&executable, Path::new(clip.file.path()))?;
                    wait_voice_player(&mut child, || cancel.has_changed().is_err())
                })();
                let _ = finished.send(());
                let _ = reply.send(preview);
            })
            .map_err(|_| "Couldn't start the voice preview.")?;
        result
            .await
            .unwrap_or(Err("The voice preview stopped unexpectedly."))
    }

    /// Queues a thumbnail request for the active chat.
    pub(crate) async fn load_media_preview(
        &self,
        chat_id: i64,
        request_id: u64,
        source: MediaSource,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::LoadMediaPreview {
            chat_id: Some(chat_id),
            request_id,
            source,
        })
        .await
    }

    /// Queues a small avatar independently of the open chat.
    pub(crate) async fn load_chat_avatar(
        &self,
        request_id: u64,
        source: MediaSource,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::LoadMediaPreview {
            chat_id: None,
            request_id,
            source,
        })
        .await
    }

    /// Queues a cancellable request for the visible video's inline frames.
    pub(crate) async fn load_video_preview(
        &self,
        chat_id: i64,
        request_id: u64,
        source: VideoPreviewSource,
        cancel: watch::Receiver<()>,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::LoadVideoPreview {
            chat_id,
            request_id,
            source,
            cancel,
        })
        .await
    }

    /// Queues the full-size media operation requested from an active chat.
    pub(crate) async fn open_media(
        &self,
        address: MessageAddress,
        request_id: u64,
        source: MediaViewSource,
        controls: watch::Receiver<VideoControls>,
        frames: Option<watch::Sender<VideoUpdate>>,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::OpenMedia {
            address,
            request_id,
            source,
            controls,
            frames,
        })
        .await
    }

    /// Queues a document transfer initiated from a message row.
    pub(crate) async fn download_document(
        &self,
        request_id: u64,
        address: MessageAddress,
        file_id: i32,
        cancel: watch::Receiver<()>,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::DownloadDocument {
            request_id,
            address,
            file_id,
            cancel,
        })
        .await
    }

    /// Resolves the original messages for a bounded batch of reply rows.
    pub(crate) async fn resolve_replies(
        &self,
        chat_id: i64,
        message_ids: Vec<i64>,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::ResolveReplies {
            chat_id,
            message_ids,
        })
        .await
    }

    /// Asks Telegram to forward one message with its attribution intact.
    pub(crate) async fn forward(
        &self,
        from_chat_id: i64,
        message_id: i64,
        to_chat_id: i64,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::Forward {
            from_chat_id,
            message_id,
            to_chat_id,
        })
        .await
    }

    /// Inspects or changes a message through the TDLib worker.
    pub(crate) async fn message_action(
        &self,
        address: MessageAddress,
        request_id: u64,
        action: MessageAction,
    ) -> Result<(), AdapterCommandError> {
        self.send_command(BackendCommand::MessageAction {
            address,
            request_id,
            action,
        })
        .await
    }

    async fn send_command(&self, command: BackendCommand) -> Result<(), AdapterCommandError> {
        self.commands
            .send(command)
            .await
            .map_err(|_| AdapterCommandError::WorkerStopped)
    }

    /// Streams shared authorization events into iced.
    pub(crate) fn subscription(&self) -> Subscription<BackendEvent> {
        Subscription::run_with(self.events.clone(), subscription_stream)
    }
}

fn subscription_stream(
    source: &SubscriptionSource,
) -> iced::futures::stream::BoxStream<'static, BackendEvent> {
    let receiver = Arc::clone(&source.receiver);

    Box::pin(stream::channel(
        EVENT_CHANNEL_CAPACITY,
        async move |mut output| {
            let mut receiver = receiver.lock().await;
            while let Some(event) = receiver.recv().await {
                if output.send(event).await.is_err() {
                    break;
                }
            }
        },
    ))
}

fn receive_updates(
    client_id: i32,
    sender: mpsc::Sender<(tdlib_rs::enums::Update, i32)>,
    overflow_sender: mpsc::Sender<()>,
    running: Arc<AtomicBool>,
    closed: watch::Sender<Option<i32>>,
    folders: watch::Sender<Option<(i32, Vec<ChatFolder>)>>,
) {
    while running.load(Ordering::Acquire) {
        if let Some(update) = tdlib_rs::receive() {
            // Folder metadata is a snapshot. Coalesce it independently of
            // history traffic so the latest list survives update overflow.
            let update = match update {
                (tdlib_rs::enums::Update::ChatFolders(update), client_id) => {
                    folders.send_replace(Some((client_id, mapping::chat_folders(update))));
                    continue;
                }
                update => update,
            };
            if mapping::authorization_state(&update.0) == Some(AuthorizationState::Closed) {
                closed.send_replace(Some(update.1));
            }
            match sender.try_send(update) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(_)) => {
                    // Never block TDLib's only receive thread: responses to
                    // pending API requests are delivered through the same call.
                    let _ = overflow_sender.try_send(());
                }
                Err(mpsc::error::TrySendError::Closed(_)) => break,
            }
        }
    }
    tracing::debug!(client_id, "TDLib update receiver stopped");
}

async fn close_tdlib(
    client_id: i32,
    closed: &mut watch::Receiver<Option<i32>>,
) -> Result<(), AdapterCommandError> {
    tokio::time::timeout(SHUTDOWN_TIMEOUT, async {
        let on_closed = closed.wait_for(|last_closed| *last_closed == Some(client_id));
        tokio::pin!(on_closed);
        tokio::select! {
            biased;
            result = &mut on_closed => {
                result.map_err(|_| AdapterCommandError::WorkerStopped)?;
            }
            result = tdlib_rs::functions::close(client_id) => {
                if let Err(error) = result {
                    warn!(code = error.code, "TDLib close request returned an error");
                }
                on_closed.await.map_err(|_| AdapterCommandError::WorkerStopped)?;
            }
        }
        tracing::debug!("TDLib databases closed");
        Ok(())
    })
    .await
    .map_err(|_| AdapterCommandError::ShutdownTimedOut)?
}

#[allow(clippy::too_many_arguments)]
async fn run_supervisor(
    active_client_id: &mut i32,
    staged_uploads: &mut HashMap<(i64, i64), LocalAttachment>,
    use_test_dc: bool,
    credentials: Option<(i32, String)>,
    data_dir: PathBuf,
    mut commands: mpsc::Receiver<BackendCommand>,
    updates: &mut mpsc::Receiver<(tdlib_rs::enums::Update, i32)>,
    mut update_overflows: mpsc::Receiver<()>,
    mut folders: watch::Receiver<Option<(i32, Vec<ChatFolder>)>>,
    events: mpsc::Sender<BackendEvent>,
) {
    let mut client_id = *active_client_id;
    let mut client_closed = false;
    let mut active_chat_list = ChatList::Main;
    let mut latest_chat_page_request = 0;
    let mut account_user_id = None;
    let mut notification_scopes_loaded = false;
    let mut open_chat_id = None;
    let mut open_chat_type = None;
    let mut pending_message_ids = HashMap::new();
    let mut draft_revisions = std::collections::VecDeque::new();
    let mut pending_forward = None;
    let mut background_requests = JoinSet::new();
    let mut notification_lookups = JoinSet::new();
    let mut notification_settings_jobs = JoinSet::new();
    let mut history_page_job: Option<(u64, tokio::task::AbortHandle)> = None;
    let mut open_history_job: Option<tokio::task::AbortHandle> = None;
    let mut chat_page_job: Option<tokio::task::AbortHandle> = None;
    loop {
        tokio::select! {
            Some(result) = background_requests.join_next(), if !background_requests.is_empty() => {
                if let Ok(mut event) = result {
                    match &mut event {
                        BackendEvent::ChatHistoryLoaded { chat_id, messages, .. } => {
                            use_local_message_ids(*chat_id, messages, &pending_message_ids);
                        }
                        BackendEvent::LocatedHistory { request, result: Ok(window) } => {
                            use_local_message_ids(request.address.chat_id, &mut window.messages, &pending_message_ids);
                        }
                        BackendEvent::HistoryPageLoaded { messages, .. } => {
                            if let Some(chat_id) = open_chat_id {
                                use_local_message_ids(chat_id, messages, &pending_message_ids);
                            }
                        }
                        _ => {}
                    }
                    if events.send(event).await.is_err() {
                        break;
                    }
                }
            }
            Ok(()) = folders.changed() => {
                let snapshot = folders.borrow_and_update().clone();
                if let Some((folder_client, tabs)) = snapshot
                    && folder_client == client_id
                    && !client_closed
                    && events.send(BackendEvent::ChatFoldersUpdated(tabs)).await.is_err()
                {
                    break;
                }
            }
            Some(result) = notification_lookups.join_next(), if !notification_lookups.is_empty() => {
                if let Ok(Ok(Some(event))) = result
                    && events.send(event).await.is_err()
                {
                    break;
                }
            }
            Some(result) = notification_settings_jobs.join_next(), if !notification_settings_jobs.is_empty() => {
                if let Ok(Some(event)) = result && events.send(event).await.is_err() {
                    break;
                }
            }
            command = commands.recv() => match command {
                Some(BackendCommand::Initialize) => {
                    if client_closed {
                        client_id = tdlib_rs::create_client();
                        *active_client_id = client_id;
                        client_closed = false;
                    }
                    if tdlib_rs::functions::set_log_verbosity_level(2, client_id).await.is_err() {
                        warn!("could not lower TDLib log verbosity");
                    }
                    match tdlib_rs::functions::get_authorization_state(client_id).await {
                        Ok(state) => {
                            let state = mapping::authorization_state_from_tdlib(&state);
                            if events.send(BackendEvent::AuthorizationChanged(state)).await.is_err() {
                                break;
                            }
                        }
                        Err(error) => {
                            warn!(code = error.code, "could not read TDLib authorization state");
                        }
                    }
                }
                Some(BackendCommand::LogOut) => {
                    if let Some(job) = open_history_job.take() {
                        job.abort();
                    }
                    if let Some((_, job)) = history_page_job.take() {
                        job.abort();
                    }
                    if let Err(error) = tdlib_rs::functions::log_out(client_id).await {
                        let _ = events.send(BackendEvent::AuthorizationError(
                            mapping::authorization_error(error.message),
                        )).await;
                    }
                }
                Some(BackendCommand::SubmitPhone(phone)) => {
                    if let Err(error) = tdlib_rs::functions::set_authentication_phone_number(
                        phone,
                        None,
                        client_id,
                    ).await {
                        let _ = events.send(BackendEvent::AuthorizationError(
                            mapping::authorization_error(error.message),
                        )).await;
                    }
                }
                Some(BackendCommand::SubmitCode(code)) => {
                    if let Err(error) = tdlib_rs::functions::check_authentication_code(code, client_id).await {
                        let _ = events.send(BackendEvent::AuthorizationError(
                            mapping::authorization_error(error.message),
                        )).await;
                    }
                }
                Some(BackendCommand::SubmitPassword(password)) => {
                    if let Err(error) = tdlib_rs::functions::check_authentication_password(password, client_id).await {
                        let _ = events.send(BackendEvent::AuthorizationError(
                            mapping::authorization_error(error.message),
                        )).await;
                    }
                }
                Some(BackendCommand::LoadChatPage(query)) => {
                    if query.request_id < latest_chat_page_request {
                        continue;
                    }
                    latest_chat_page_request = query.request_id;
                    if client_closed {
                        let _ = events.send(BackendEvent::ChatPageFailed {
                            request_id: query.request_id,
                            message: "Telegram is no longer connected.".into(),
                        }).await;
                        continue;
                    }
                    if let Some(job) = chat_page_job.take() {
                        job.abort();
                    }
                    if account_user_id.is_none() {
                        account_user_id = tokio::time::timeout(
                            INITIALIZATION_TIMEOUT, tdlib_rs::functions::get_me(client_id),
                        ).await.ok().and_then(Result::ok).map(mapping::user_id);
                    }
                    if let Some(id) = account_user_id {
                        let _ = events.send(BackendEvent::AccountIdentified(id)).await;
                    }
                    if !notification_scopes_loaded {
                        notification_scopes_loaded = true;
                        for scope in crate::domain::NotificationScope::ALL {
                            notification_settings_jobs.spawn(async move {
                                let scope_settings = tdlib_rs::functions::get_scope_notification_settings(
                                    mapping::td_notification_scope(scope), client_id,
                                );
                                let tdlib_rs::enums::ScopeNotificationSettings::ScopeNotificationSettings(settings) =
                                    tokio::time::timeout(NOTIFICATION_LOOKUP_TIMEOUT, scope_settings)
                                        .await.ok()?.ok()?;
                                Some(BackendEvent::ScopeMuteChanged(scope, mapping::mute_until(settings.mute_for)))
                            });
                        }
                    }
                    active_chat_list = query.list;
                    chat_page_job = Some(background_requests.spawn(
                        load_chat_page(query, client_id, account_user_id),
                    ));
                }
                Some(BackendCommand::MuteDeadline { deadline, mut cancel }) => {
                    notification_settings_jobs.spawn(async move {
                        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |time| time.as_secs() as i64);
                        let remaining = deadline.saturating_sub(now).max(0) as u64;
                        tokio::select! {
                            _ = cancel.changed() => None,
                            _ = tokio::time::sleep(Duration::from_secs(remaining)) => Some(BackendEvent::MuteDeadlineReached(deadline)),
                        }
                    });
                }
                Some(BackendCommand::LoadPinned { chat_id, request_id, from }) => {
                    background_requests.spawn(load_pinned(chat_id, request_id, from, client_id));
                }
                Some(BackendCommand::ChatAction { chat_id, request_id, action }) => {
                    background_requests.spawn(async move {
                        let result = tokio::time::timeout(HISTORY_TIMEOUT,
                            perform_chat_action(chat_id, action, client_id)
                        ).await.unwrap_or(Err("Telegram did not confirm the chat action."));
                        BackendEvent::ChatActionFinished { chat_id, request_id, result }
                    });
                }
                Some(BackendCommand::LoadPeerDetails { chat_id, request_id }) => {
                    background_requests.spawn(async move {
                        let result = tokio::time::timeout(HISTORY_TIMEOUT, load_peer_details(chat_id, client_id))
                            .await.unwrap_or(Err("Loading the profile timed out."));
                        BackendEvent::PeerDetailsLoaded { address: chat_id, request_id, result }
                    });
                }
                Some(BackendCommand::LoadGroupMembers { chat_id, offset, request_id }) => {
                    background_requests.spawn(async move {
                        let result = tokio::time::timeout(HISTORY_TIMEOUT, load_group_members(chat_id, offset, client_id))
                            .await.unwrap_or(Err("Loading members timed out."));
                        BackendEvent::GroupMembersLoaded { chat_id, request_id, result }
                    });
                }
                Some(BackendCommand::LoadStickerPacks(request_id)) => {
                    background_requests.spawn(async move {
                        let result = tokio::time::timeout(HISTORY_TIMEOUT,
                            tdlib_rs::functions::get_installed_sticker_sets(tdlib_rs::enums::StickerType::Regular, client_id)
                        ).await.ok().and_then(Result::ok).map(mapping::sticker_packs)
                        .ok_or("Couldn't load installed sticker packs.");
                        BackendEvent::StickerPacks { request_id, result }
                    });
                }
                Some(BackendCommand::LoadStickerPack { set_id, request_id }) => {
                    background_requests.spawn(async move {
                        let result = tokio::time::timeout(HISTORY_TIMEOUT,
                            tdlib_rs::functions::get_sticker_set(set_id, client_id)
                        ).await.ok().and_then(Result::ok).map(mapping::stickers)
                        .ok_or("Couldn't load this sticker pack.");
                        BackendEvent::StickerPackLoaded { request_id, result }
                    });
                }
                Some(BackendCommand::ResolveLink { request_id, url, mut cancel }) => {
                    if cancel.has_changed().is_ok() {
                        background_requests.spawn(async move {
                            let result = tokio::select! {
                                biased;
                                _ = cancel.changed() => Err("Opening the link was cancelled."),
                                result = tokio::time::timeout(HISTORY_TIMEOUT, resolve_link(url, client_id)) =>
                                    result.unwrap_or(Err("Opening the Telegram link timed out.")),
                            };
                            BackendEvent::LinkResolved { request_id, result }
                        });
                    }
                }
                Some(BackendCommand::Search { request, mut cancel }) => {
                    if cancel.has_changed().is_ok() {
                        background_requests.spawn(async move {
                            let request_id = request.id;
                            let result = tokio::select! {
                                biased;
                                _ = cancel.changed() => Err("Search cancelled."),
                                result = tokio::time::timeout(HISTORY_TIMEOUT, search_page(request, client_id)) =>
                                    result.unwrap_or(Err("Search timed out.")),
                            };
                            BackendEvent::SearchFinished { request_id, result }
                        });
                    }
                }
                Some(BackendCommand::OpenChat { chat_id, request_id, location }) => {
                    let started = std::time::Instant::now();
                    tracing::debug!(target: "tg_desktop_rs::perf", event = "backend_open_start");
                    if let Some((_, job)) = history_page_job.take() {
                        job.abort();
                    }
                    if let Some(job) = open_history_job.take() {
                        job.abort();
                    }
                    if open_chat_id != Some(chat_id) {
                        if let Some(previous) = open_chat_id.take() {
                            open_chat_type = None;
                            let _ = tokio::time::timeout(
                                INITIALIZATION_TIMEOUT, tdlib_rs::functions::close_chat(previous, client_id),
                            ).await;
                        }
                        let opened = tokio::time::timeout(
                            INITIALIZATION_TIMEOUT, tdlib_rs::functions::open_chat(chat_id, client_id),
                        ).await;
                        let failure = match opened {
                            Ok(Ok(())) => None,
                            Ok(Err(error)) => Some(format!("Could not open chat (error {}).", error.code)),
                            Err(_) => Some("Opening the chat timed out.".into()),
                        };
                        if let Some(message) = failure {
                            tracing::debug!(
                                target: "tg_desktop_rs::perf", event = "backend_open_finish",
                                elapsed_us = started.elapsed().as_micros() as u64, ok = false,
                            );
                            let event = location.map_or(
                                BackendEvent::ChatHistoryError { chat_id, request_id, message },
                                |request| BackendEvent::LocatedHistory { request, result: Err("Could not open the chat.") },
                            );
                            let _ = events.send(event).await;
                            continue;
                        }
                        open_chat_id = Some(chat_id);
                    }
                    let (peer, permissions, summary) = refresh_send_permissions(chat_id, client_id, account_user_id).await;
                    open_chat_type = peer;
                    if let Some(summary) = summary
                        && events.send(BackendEvent::OpenChatSummary(summary)).await.is_err()
                    {
                        break;
                    }
                    if events.send(BackendEvent::ChatSendPermissions { chat_id, permissions }).await.is_err() {
                        break;
                    }
                    background_requests.spawn(load_pinned(chat_id, request_id, None, client_id));
                    open_history_job = Some(if let Some(location) = location {
                        background_requests.spawn(load_located_history(location, client_id))
                    } else {
                        background_requests.spawn(load_open_history(chat_id, request_id, client_id, started))
                    });
                }
                Some(BackendCommand::LoadMediaPreview { chat_id, request_id, source }) => {
                    if !client_closed && (chat_id.is_none() || open_chat_id == chat_id) {
                        background_requests.spawn(async move {
                            BackendEvent::MediaPreviewLoaded {
                                request_id,
                                pixels: load_media_preview(client_id, source, chat_id.is_none()).await,
                            }
                        });
                    } else {
                        let _ = events.send(BackendEvent::MediaPreviewLoaded {
                            request_id,
                            pixels: None,
                        }).await;
                    }
                }
                Some(BackendCommand::LoadVideoPreview { chat_id, request_id, source, cancel }) => {
                    if open_chat_id == Some(chat_id) && !client_closed {
                        background_requests.spawn(async move {
                            BackendEvent::VideoPreviewLoaded {
                                request_id,
                                frames: load_video_preview(client_id, source, cancel).await,
                            }
                        });
                    } else {
                        let _ = events.send(BackendEvent::VideoPreviewLoaded {
                            request_id,
                            frames: Vec::new(),
                        }).await;
                    }
                }
                Some(BackendCommand::OpenMedia { address, request_id, source, controls, frames }) => {
                    if open_chat_id == Some(address.chat_id) && !client_closed {
                        let updates = events.clone();
                        background_requests.spawn(async move {
                            BackendEvent::MediaViewFinished {
                                request_id,
                                result: open_media(client_id, request_id, address, source, controls, frames, &updates).await,
                            }
                        });
                    } else {
                        let _ = events.send(BackendEvent::MediaViewFinished {
                            request_id,
                            result: Err("The message is no longer in the active chat."),
                        }).await;
                    }
                }
                Some(BackendCommand::DownloadDocument { request_id, address, file_id, cancel }) => {
                    let updates = events.clone();
                    background_requests.spawn(async move {
                        let result = if client_closed {
                            Err("Telegram is unavailable.")
                        } else {
                            download_document(client_id, request_id, address, file_id, cancel, &updates).await
                        };
                        BackendEvent::DocumentFinished { request_id, result }
                    });
                }
                Some(BackendCommand::MarkRead { address, request_id }) => {
                    if open_chat_id == Some(address.chat_id) && !client_closed {
                        background_requests.spawn(async move {
                            let accepted = match tdlib_rs::functions::view_messages(
                                address.chat_id,
                                vec![address.message_id],
                                Some(tdlib_rs::enums::MessageSource::ChatHistory),
                                false,
                                client_id,
                            ).await {
                                Ok(()) => true,
                                Err(error) => {
                                    tracing::debug!(code = error.code, "TDLib rejected read receipt");
                                    false
                                }
                            };
                            BackendEvent::ReadReceiptFinished { request_id, accepted }
                        });
                    } else {
                        let _ = events.send(BackendEvent::ReadReceiptFinished {
                            request_id, accepted: false,
                        }).await;
                    }
                }
                Some(BackendCommand::LoadHistoryPage { chat_id, boundary, edge, request_id }) => {
                    if open_chat_id != Some(chat_id) || client_closed {
                        let _ = events.send(BackendEvent::HistoryPageFailed {
                            request_id,
                            message: "The chat is no longer open.".into(),
                        }).await;
                        continue;
                    }
                    if history_page_job
                        .as_ref()
                        .is_some_and(|(active, _)| *active >= request_id)
                    {
                        continue;
                    }
                    if let Some((_, job)) = history_page_job.take() {
                        job.abort();
                    }
                    let job = background_requests.spawn(
                        load_history_page(chat_id, boundary, edge, request_id, client_id),
                    );
                    history_page_job = Some((request_id, job));
                }
                Some(BackendCommand::SendMessages { chat_id, messages, reply_to }) => {
                    for outgoing in messages {
                        let message_id = outgoing.local_id;
                        if pending_message_ids.len() >= MAX_PENDING_SENDS {
                            let _ = events.send(BackendEvent::MessageSendRejected {
                                chat_id, message_id, reason: crate::domain::SendFailure::QueueFull,
                            }).await;
                            continue;
                        }
                        let content = if let Some(clip) = &outgoing.voice {
                            mapping::input_voice(clip)
                        } else if let Some(sticker) = outgoing.sticker {
                            mapping::input_sticker(sticker)
                        } else {
                            mapping::outgoing_content(outgoing.text, outgoing.document.as_ref(), outgoing.photo_dimensions)
                        };
                        let submission_key = (chat_id, message_id);
                        let upload = outgoing.voice.map(|clip| clip.file).or(outgoing.document);
                        if let Some(document) = upload.filter(LocalAttachment::is_staged) {
                            // Hold the path even if shutdown interrupts the TDLib request.
                            staged_uploads.insert(submission_key, document);
                        }
                        let sent = tdlib_rs::functions::send_message(
                            chat_id, None, reply_to.map(mapping::input_reply), None, content, client_id,
                        ).await;
                        let staged = staged_uploads.remove(&submission_key);
                        match sent {
                            Ok(tdlib_rs::enums::Message::Message(message)) => {
                                if matches!(message.sending_state, Some(tdlib_rs::enums::MessageSendingState::Pending(_))) {
                                    let key = (chat_id, message.id);
                                    if let Some(staged) = staged {
                                        staged_uploads.insert(key, staged);
                                    }
                                    pending_message_ids.insert(key, message_id);
                                } else {
                                    let old_message_id = message.id;
                                    let message = map_message(message, client_id).await;
                                    let _ = events.send(BackendEvent::MessageSendResolved {
                                        chat_id, old_message_id, local_message_id: Some(message_id), message: Box::new(message),
                                    }).await;
                                }
                            }
                            Err(error) => {
                                warn!(code = error.code, "Telegram rejected an outgoing message");
                                let _ = events.send(BackendEvent::MessageSendRejected {
                                    chat_id,
                                    message_id,
                                    reason: mapping::send_failure_reason(&error),
                                }).await;
                            }
                        }
                    }
                }
                Some(BackendCommand::ReadDraft { chat_id, request }) => {
                    background_requests.spawn(async move {
                        let draft = tokio::time::timeout(HISTORY_TIMEOUT, tdlib_rs::functions::get_chat(chat_id, client_id))
                            .await.ok().and_then(Result::ok)
                            .and_then(|tdlib_rs::enums::Chat::Chat(chat)| mapping::remote_draft(chat.draft_message));
                        BackendEvent::ChatDraft { chat_id, request: Some(request), draft }
                    });
                }
                Some(BackendCommand::SyncDraft { chat_id, revision, text }) => {
                    if let Some(index) = draft_revisions.iter().position(|&(id, _)| id == chat_id) {
                        if draft_revisions[index].1 > revision {
                            continue;
                        }
                        draft_revisions.remove(index);
                    }
                    draft_revisions.push_front((chat_id, revision));
                    draft_revisions.truncate(150);
                    let date = (revision / 1000).min(i32::MAX as u64) as i32;
                    let accepted = tokio::time::timeout(INITIALIZATION_TIMEOUT,
                        tdlib_rs::functions::set_chat_draft_message(chat_id, None, mapping::td_draft(text, date), client_id),
                    ).await.is_ok_and(|result| result.is_ok());
                    let _ = events.send(BackendEvent::DraftSynced { chat_id, revision, accepted }).await;
                }
                Some(BackendCommand::ResolveReplies { chat_id, message_ids }) => {
                    background_requests.spawn(resolve_replies(chat_id, message_ids, client_id));
                }
                Some(BackendCommand::MessageAction { address, request_id, action }) => {
                    let inspect = matches!(action, MessageAction::Inspect);
                    let request = perform_message_action(address, request_id, action, client_id);
                    if inspect {
                        let _ = events.send(request.await).await;
                    } else {
                        background_requests.spawn(request);
                    }
                }
                Some(BackendCommand::Forward { from_chat_id, message_id, to_chat_id }) => {
                    match forward_message(from_chat_id, message_id, to_chat_id, client_id).await {
                        Ok(message) if matches!(message.sending_state, Some(tdlib_rs::enums::MessageSendingState::Pending(_))) => {
                            pending_forward = Some((to_chat_id, message.id));
                        }
                        Ok(message) if message.sending_state.is_none() => {
                            let message = map_message(message, client_id).await;
                            let _ = events.send(BackendEvent::NewMessage { chat_id: to_chat_id, message }).await;
                            let _ = events.send(BackendEvent::ForwardFinished { result: Ok(()), discarded_message: None }).await;
                        }
                        result => {
                            let reason = result.err().unwrap_or("Telegram couldn't forward the message.");
                            let _ = events.send(BackendEvent::ForwardFinished { result: Err(reason.into()), discarded_message: None }).await;
                        }
                    }
                }
                None => break,
            },
            update = updates.recv() => match update {
                Some((update, update_client_id)) if update_client_id == client_id => {
                    if let Some(state) = mapping::connection_state(&update) {
                        if events.send(BackendEvent::ConnectionChanged(state)).await.is_err() {
                            break;
                        }
                        continue;
                    }
                    if let Some(state) = mapping::authorization_state(&update) {
                        if state == AuthorizationState::Closed {
                            if let Some(job) = open_history_job.take() {
                                job.abort();
                            }
                            if let Some((_, job)) = history_page_job.take() {
                                job.abort();
                            }
                            if let Some(job) = chat_page_job.take() {
                                job.abort();
                            }
                            notification_lookups.abort_all();
                            notification_settings_jobs.abort_all();
                            active_chat_list = ChatList::Main;
                            client_closed = true;
                            account_user_id = None;
                            notification_scopes_loaded = false;
                            open_chat_id = None;
                            open_chat_type = None;
                            pending_message_ids.clear();
                            draft_revisions.clear();
                            staged_uploads.clear();
                            pending_forward = None;
                        }
                        if events.send(BackendEvent::AuthorizationChanged(state)).await.is_err() {
                            break;
                        }
                        if state == AuthorizationState::WaitTdlibParameters
                            && let Some(error) = configure_tdlib(
                                client_id,
                                use_test_dc,
                                credentials.as_ref(),
                                &data_dir,
                            ).await {
                            let _ = events
                                .send(BackendEvent::AuthorizationError(error.into()))
                                .await;
                        }
                    }
                    if let (Some(chat_id), Some(peer)) = (open_chat_id, &open_chat_type)
                        && mapping::send_permissions_changed(&update, chat_id, peer)
                    {
                        let (peer, permissions, _) = refresh_send_permissions(chat_id, client_id, account_user_id).await;
                        if peer.is_some() {
                            open_chat_type = peer;
                        }
                        if events.send(BackendEvent::ChatSendPermissions { chat_id, permissions }).await.is_err() {
                            break;
                        }
                    }
                    let removed = mapping::chat_removed_from_list(&update, active_chat_list);
                    if let Some(chat_id) = removed
                        && events.send(BackendEvent::ChatRemoved(active_chat_list, chat_id)).await.is_err()
                    {
                        break;
                    }
                    let chat_event = if let tdlib_rs::enums::Update::NewChat(new_chat) = &update {
                        mapping::chat_list_change(&new_chat.chat, account_user_id, active_chat_list, open_chat_id)
                    } else if let Some(chat_id) = mapping::chat_update_id(&update)
                        && (removed.is_none() || open_chat_id == Some(chat_id))
                    {
                        match tdlib_rs::functions::get_chat(chat_id, client_id).await {
                            Ok(tdlib_rs::enums::Chat::Chat(chat)) if removed.is_some() => Some(
                                BackendEvent::OpenChatSummary(mapping::chat_summary(&chat, account_user_id, 0)),
                            ),
                            Ok(tdlib_rs::enums::Chat::Chat(chat)) =>
                                mapping::chat_list_change(&chat, account_user_id, active_chat_list, open_chat_id),
                            Err(error) => {
                                warn!(code = error.code, "could not read chat after Telegram update");
                                None
                            }
                        }
                    } else {
                        None
                    };
                    if let Some(event) = chat_event && events.send(event).await.is_err() {
                        break;
                    }
                    if let tdlib_rs::enums::Update::DeleteMessages(deletion) = &update
                        && !deletion.from_cache
                    {
                        for id in &deletion.message_ids {
                            let key = (deletion.chat_id, *id);
                            staged_uploads.remove(&key);
                            if let Some(message_id) = pending_message_ids.remove(&key) {
                                let _ = events.send(BackendEvent::MessageSendRejected {
                                    chat_id: deletion.chat_id,
                                    message_id,
                                    reason: crate::domain::SendFailure::Rejected,
                                }).await;
                            }
                        }
                    }
                    match update {
                        tdlib_rs::enums::Update::ChatDraftMessage(update) if open_chat_id == Some(update.chat_id) => {
                            let _ = events.send(BackendEvent::ChatDraft { chat_id: update.chat_id, request: None,
                                draft: mapping::remote_draft(update.draft_message) }).await;
                        }
                        tdlib_rs::enums::Update::NewMessage(update) => {
                            let chat_id = update.message.chat_id;
                            if cfg!(target_os = "linux")
                                && !update.message.is_outgoing
                                && notification_lookups.len() < NOTIFICATION_LOOKUP_LIMIT
                            {
                                let address = MessageAddress { chat_id, message_id: update.message.id };
                                notification_lookups.spawn(tokio::time::timeout(
                                    NOTIFICATION_LOOKUP_TIMEOUT, notification_candidate(address, client_id),
                                ));
                            }
                            if open_chat_id != Some(chat_id) {
                                continue;
                            }
                            let mut message = map_message(update.message, client_id).await;
                            if let Some(id) = pending_message_ids.get(&(chat_id, message.id)) {
                                message.id = *id;
                            }
                            if events.send(BackendEvent::NewMessage { chat_id, message }).await.is_err() {
                                break;
                            }
                        }
                        tdlib_rs::enums::Update::MessageSendSucceeded(update) => {
                            let chat_id = update.message.chat_id;
                            let old_message_id = update.old_message_id;
                            let key = (chat_id, old_message_id);
                            staged_uploads.remove(&key);
                            let local_message_id = pending_message_ids.remove(&key);
                            if open_chat_id == Some(chat_id) || local_message_id.is_some() {
                                let message = map_message(update.message, client_id).await;
                                if events.send(BackendEvent::MessageSendResolved {
                                    chat_id, old_message_id, local_message_id, message: Box::new(message),
                                }).await.is_err() {
                                    break;
                                }
                            }
                            if pending_forward == Some(key) {
                                pending_forward = None;
                                let _ = events.send(BackendEvent::ForwardFinished { result: Ok(()), discarded_message: None }).await;
                            }
                        }
                        tdlib_rs::enums::Update::MessageSendFailed(update) => {
                            let chat_id = update.message.chat_id;
                            let old_message_id = update.old_message_id;
                            let key = (chat_id, old_message_id);
                            staged_uploads.remove(&key);
                            let local_message_id = pending_message_ids.remove(&key);
                            if pending_forward == Some(key) {
                                pending_forward = None;
                                let _ = events.send(BackendEvent::ForwardFinished {
                                    result: Err("Telegram couldn't forward the message.".into()),
                                    discarded_message: Some(key),
                                }).await;
                            } else if open_chat_id == Some(chat_id) || local_message_id.is_some() {
                                let message = map_message(update.message, client_id).await;
                                if events.send(BackendEvent::MessageSendResolved {
                                    chat_id, old_message_id, local_message_id, message: Box::new(message),
                                }).await.is_err() {
                                    break;
                                }
                            }
                        }
                        update => {
                            if let Some(event) = mapping::message_change(update)
                                && events.send(event).await.is_err()
                            {
                                break;
                            }
                        }
                    }
                }
                Some(_) => {}
                None => break,
            },
            overflow = update_overflows.recv() => match overflow {
                Some(()) => {
                    warn!("TDLib update queue overflowed; resynchronizing authorization and chats");
                    if pending_forward.take().is_some() {
                        let _ = events.send(BackendEvent::ForwardFinished {
                            result: Err("Telegram did not confirm whether the message was forwarded.".into()),
                            discarded_message: None,
                        }).await;
                    }
                    for ((chat_id, _), message_id) in pending_message_ids.drain() {
                        let _ = events.send(BackendEvent::MessageSendRejected {
                            chat_id, message_id, reason: crate::domain::SendFailure::Unconfirmed,
                        }).await;
                    }
                    match tdlib_rs::functions::get_authorization_state(client_id).await {
                        Ok(td_state) => {
                            let state = mapping::authorization_state_from_tdlib(&td_state);
                            if state == AuthorizationState::Closed {
                                if let Some(job) = open_history_job.take() {
                                    job.abort();
                                }
                                if let Some((_, job)) = history_page_job.take() {
                                    job.abort();
                                }
                                if let Some(job) = chat_page_job.take() {
                                    job.abort();
                                }
                                notification_lookups.abort_all();
                                notification_settings_jobs.abort_all();
                                notification_scopes_loaded = false;
                                active_chat_list = ChatList::Main;
                                client_closed = true;
                                account_user_id = None;
                                open_chat_id = None;
                                open_chat_type = None;
                                pending_message_ids.clear();
                                draft_revisions.clear();
                                staged_uploads.clear();
                                pending_forward = None;
                            }
                            if events.send(BackendEvent::AuthorizationChanged(state)).await.is_err() {
                                break;
                            }
                            if state == AuthorizationState::Ready {
                                prune_staged_uploads(staged_uploads, client_id).await;
                                let _ = events.send(BackendEvent::ChatListInvalidated).await;
                            } else if state == AuthorizationState::WaitTdlibParameters
                                && let Some(error) = configure_tdlib(
                                    client_id,
                                    use_test_dc,
                                    credentials.as_ref(),
                                    &data_dir,
                                ).await
                            {
                                let _ = events
                                    .send(BackendEvent::AuthorizationError(error.into()))
                                    .await;
                            }
                        }
                        Err(error) => {
                            warn!(code = error.code, "could not resynchronize TDLib authorization state");
                        }
                    }
                }
                None => break,
            },
        }
    }
}

async fn prune_staged_uploads(
    staged_uploads: &mut HashMap<(i64, i64), LocalAttachment>,
    client_id: i32,
) {
    use tdlib_rs::{enums, functions};

    // Reconcile leases if the terminal update was dropped by the update queue.
    let checks = staged_uploads
        .keys()
        .copied()
        .map(|(chat_id, message_id)| async move {
            let finished = match functions::get_message(chat_id, message_id, client_id).await {
                Ok(enums::Message::Message(message)) => !matches!(
                    message.sending_state,
                    Some(enums::MessageSendingState::Pending(_))
                ),
                Err(error) => error.code == 404,
            };
            ((chat_id, message_id), finished)
        });
    let checks = iced::futures::future::join_all(checks);
    if let Ok(results) = tokio::time::timeout(Duration::from_secs(1), checks).await {
        for (key, finished) in results {
            if finished {
                staged_uploads.remove(&key);
            }
        }
    }
}

async fn perform_chat_action(
    chat_id: i64,
    action: ChatAction,
    client_id: i32,
) -> Result<(), &'static str> {
    match action {
        ChatAction::Pin { list, pinned } => tdlib_rs::functions::toggle_chat_is_pinned(
            mapping::td_chat_list(list),
            chat_id,
            pinned,
            client_id,
        )
        .await
        .map_err(|error| {
            if error.message.contains("PINNED_TOO_MUCH") {
                "Telegram's pin limit for this list has been reached."
            } else {
                "Telegram couldn't change the chat pin."
            }
        }),
        ChatAction::MoveTo(list) => {
            let list = mapping::td_chat_list(list);
            let error = "Telegram couldn't move this chat.";
            let tdlib_rs::enums::ChatLists::ChatLists(available) =
                tdlib_rs::functions::get_chat_lists_to_add_chat(chat_id, client_id)
                    .await
                    .map_err(|_| error)?;
            if !available.chat_lists.contains(&list) {
                return Err("Telegram doesn't allow moving this chat to that list.");
            }
            tdlib_rs::functions::add_chat_to_list(chat_id, list, client_id)
                .await
                .map_err(|_| error)
        }
        ChatAction::Mute(action) => {
            let error = "Telegram couldn't change notifications for this chat.";
            let tdlib_rs::enums::Chat::Chat(chat) =
                tdlib_rs::functions::get_chat(chat_id, client_id)
                    .await
                    .map_err(|_| error)?;
            let settings = mapping::apply_mute(chat.notification_settings, action);
            tdlib_rs::functions::set_chat_notification_settings(chat_id, settings, client_id)
                .await
                .map_err(|_| error)
        }
    }
}

async fn load_peer_details(
    chat_id: i64,
    client_id: i32,
) -> Result<crate::domain::PeerDetails, &'static str> {
    use tdlib_rs::{enums, functions};

    let error = "Couldn't load this profile.";
    let enums::Chat::Chat(chat) = functions::get_chat(chat_id, client_id)
        .await
        .map_err(|_| error)?;
    let user_id = match &chat.r#type {
        enums::ChatType::Private(peer) => peer.user_id,
        enums::ChatType::Secret(peer) => peer.user_id,
        enums::ChatType::BasicGroup(peer) => {
            return functions::get_basic_group_full_info(peer.basic_group_id, client_id)
                .await
                .map(|info| mapping::basic_group_details(&chat, info))
                .map_err(|_| "Couldn't load this group.");
        }
        enums::ChatType::Supergroup(peer) => {
            return functions::get_supergroup_full_info(peer.supergroup_id, client_id)
                .await
                .map(|info| mapping::supergroup_details(&chat, info))
                .map_err(|_| "Couldn't load this group.");
        }
    };
    let (user, full) = tokio::try_join!(
        functions::get_user(user_id, client_id),
        functions::get_user_full_info(user_id, client_id),
    )
    .map_err(|_| error)?;
    Ok(mapping::profile_details(&chat, user, full))
}

async fn load_group_members(
    chat_id: i64,
    offset: i32,
    client_id: i32,
) -> Result<crate::domain::GroupMembersPage, &'static str> {
    use iced::futures::StreamExt as _;
    use tdlib_rs::{enums, functions};

    let error = "Couldn't load the available group members.";
    let limit = crate::domain::GROUP_PAGE_SIZE;
    let enums::Chat::Chat(chat) = functions::get_chat(chat_id, client_id)
        .await
        .map_err(|_| error)?;
    let (members, total) = match chat.r#type {
        enums::ChatType::BasicGroup(peer) => {
            let enums::BasicGroupFullInfo::BasicGroupFullInfo(info) =
                functions::get_basic_group_full_info(peer.basic_group_id, client_id)
                    .await
                    .map_err(|_| error)?;
            let total = info.members.len() as i32;
            (
                info.members
                    .into_iter()
                    .skip(offset as usize)
                    .take(limit as usize)
                    .collect::<Vec<_>>(),
                total,
            )
        }
        enums::ChatType::Supergroup(peer) if !peer.is_channel => {
            let enums::SupergroupFullInfo::SupergroupFullInfo(info) =
                functions::get_supergroup_full_info(peer.supergroup_id, client_id)
                    .await
                    .map_err(|_| error)?;
            if !info.can_get_members {
                return Err("Telegram restricts the member list for this group.");
            }
            let enums::ChatMembers::ChatMembers(page) = functions::get_supergroup_members(
                peer.supergroup_id,
                None,
                offset,
                limit,
                client_id,
            )
            .await
            .map_err(|_| error)?;
            (page.members, page.total_count)
        }
        _ => return Err(error),
    };
    let end = offset + members.len() as i32;
    let next = (!members.is_empty() && end < total).then_some(end);
    let names = iced::futures::stream::iter(members)
        .map(|member| async move {
            resolve_sender_name(mapping::sender_reference(&member.member_id), client_id).await
        })
        .buffered(4)
        .collect::<Vec<_>>()
        .await
        .into_boxed_slice();
    Ok(crate::domain::GroupMembersPage {
        offset,
        next,
        names,
    })
}

async fn notification_candidate(address: MessageAddress, client_id: i32) -> Option<BackendEvent> {
    use tdlib_rs::{enums, functions};

    let enums::Chat::Chat(chat) = functions::get_chat(address.chat_id, client_id).await.ok()?;
    let default_mute_for = if chat.notification_settings.use_default_mute_for {
        let enums::ScopeNotificationSettings::ScopeNotificationSettings(settings) =
            functions::get_scope_notification_settings(
                mapping::notification_scope(&chat),
                client_id,
            )
            .await
            .ok()?;
        settings.mute_for
    } else {
        0
    };
    Some(mapping::notification_candidate(
        address,
        chat,
        default_mute_for,
    ))
}

async fn resolve_link(url: Box<str>, client_id: i32) -> Result<ConversationTarget, &'static str> {
    use tdlib_rs::{enums::InternalLinkType, functions};

    let error = "Telegram could not open this link.";
    match functions::get_internal_link_type(url.into(), client_id)
        .await
        .map_err(|_| error)?
    {
        InternalLinkType::PublicChat(link) => {
            functions::search_public_chat(link.chat_username, client_id)
                .await
                .map(mapping::link_chat)
                .map_err(|_| error)
        }
        InternalLinkType::Message(link) => {
            let info = functions::get_message_link_info(link.url, client_id)
                .await
                .map_err(|_| error)?;
            mapping::link_message(info).ok_or("This Telegram message is unavailable.")
        }
        InternalLinkType::ChatInvite(link) => {
            let info = functions::check_chat_invite_link(link.invite_link, client_id)
                .await
                .map_err(|_| error)?;
            mapping::link_invite(info).ok_or("Joining chats by invite link is unavailable.")
        }
        InternalLinkType::UserPhoneNumber(link) => {
            let user = functions::search_user_by_phone_number(link.phone_number, false, client_id)
                .await
                .map_err(|_| error)?;
            functions::create_private_chat(mapping::user_id(user), false, client_id)
                .await
                .map(mapping::link_chat)
                .map_err(|_| error)
        }
        _ => Err("This Telegram link type is unavailable."),
    }
}

async fn search_page(request: SearchRequest, client_id: i32) -> Result<SearchPage, &'static str> {
    use tdlib_rs::{enums, functions};

    const PAGE_SIZE: i32 = 30;
    let error = "Telegram could not search messages.";
    let mut hits = Vec::new();
    let mut chats_unavailable = false;
    let mut messages_unavailable = false;
    let (messages, next) = match request.scope {
        SearchScope::Global => {
            if request.cursor.is_none() {
                let (server, local, public) = tokio::join!(
                    functions::search_chats_on_server(request.query.clone(), PAGE_SIZE, client_id),
                    functions::search_chats(request.query.clone(), PAGE_SIZE, client_id),
                    functions::search_public_chats(request.query.clone(), client_id),
                );
                chats_unavailable = server.is_err() || public.is_err();
                let mut ids = std::collections::HashSet::new();
                for enums::Chats::Chats(page) in [local, server, public].into_iter().flatten() {
                    for id in page.chat_ids {
                        if hits.len() >= PAGE_SIZE as usize {
                            break;
                        }
                        if ids.insert(id)
                            && let Ok(enums::Chat::Chat(chat)) =
                                functions::get_chat(id, client_id).await
                        {
                            hits.push(mapping::search_chat_hit(&chat));
                        }
                    }
                }
            }
            let offset = match request.cursor {
                Some(SearchCursor::Global(offset)) => offset,
                _ => String::new(),
            };
            let result = functions::search_messages(
                None,
                request.query,
                offset.clone(),
                PAGE_SIZE,
                None,
                None,
                0,
                0,
                client_id,
            )
            .await;
            match result {
                Ok(enums::FoundMessages::FoundMessages(page)) => {
                    let next = (!page.next_offset.is_empty() && page.next_offset != offset)
                        .then_some(SearchCursor::Global(page.next_offset));
                    (page.messages, next)
                }
                Err(_) if !hits.is_empty() => {
                    messages_unavailable = true;
                    (Vec::new(), None)
                }
                Err(_) => return Err(error),
            }
        }
        SearchScope::Chat(chat_id) => {
            let from = match request.cursor {
                Some(SearchCursor::Chat(from)) => from,
                _ => 0,
            };
            let enums::FoundChatMessages::FoundChatMessages(page) =
                functions::search_chat_messages(
                    chat_id,
                    None,
                    request.query,
                    None,
                    from,
                    0,
                    PAGE_SIZE,
                    None,
                    client_id,
                )
                .await
                .map_err(|_| error)?;
            let next = (page.next_from_message_id != 0 && page.next_from_message_id != from)
                .then_some(SearchCursor::Chat(page.next_from_message_id));
            (page.messages, next)
        }
    };
    let mut chats = HashMap::new();
    for message in messages.into_iter().take(PAGE_SIZE as usize) {
        if let std::collections::hash_map::Entry::Vacant(entry) = chats.entry(message.chat_id) {
            let chat = functions::get_chat(message.chat_id, client_id)
                .await
                .ok()
                .map_or_else(
                    || "Telegram chat".into(),
                    |enums::Chat::Chat(chat)| mapping::search_chat_title(&chat),
                );
            entry.insert(chat);
        }
        if let Some(title) = chats.get(&message.chat_id) {
            hits.push(mapping::search_message_hit(title.clone(), &message));
        }
    }
    Ok(SearchPage {
        hits,
        next,
        chats_unavailable,
        messages_unavailable,
    })
}

async fn load_located_history(request: HistoryLocation, client_id: i32) -> BackendEvent {
    use tdlib_rs::{enums, functions};

    let address = request.address;
    let result = tokio::time::timeout(HISTORY_TIMEOUT, async {
        let (enums::Message::Message(message), mut older, enums::Chat::Chat(chat)) =
            tokio::try_join!(
                functions::get_message(address.chat_id, address.message_id, client_id),
                history_before(
                    address.chat_id,
                    address.message_id,
                    CHAT_HISTORY_LIMIT - 1,
                    client_id
                ),
                functions::get_chat(address.chat_id, client_id),
            )
            .map_err(|_| "Could not find this message in the chat.")?;
        let has_older = !older.is_empty();
        let has_newer = chat
            .last_message
            .is_none_or(|last| last.id > address.message_id);
        older.push(message);
        let mut messages = map_history_messages(older, client_id).await;
        messages.sort_by_key(|message| (message.date, message.id));
        Ok(HistoryWindow {
            messages,
            has_older,
            has_newer,
        })
    })
    .await
    .unwrap_or(Err("Loading the message timed out."));
    BackendEvent::LocatedHistory { request, result }
}

async fn history_before(
    chat_id: i64,
    before: i64,
    limit: usize,
    client_id: i32,
) -> Result<Vec<tdlib_rs::types::Message>, tdlib_rs::types::Error> {
    // The API may return the boundary itself or temporarily have no rows.
    // Retry once if the response does not include a strictly older ID.
    for _ in 0..2 {
        let tdlib_rs::enums::Messages::Messages(page) = tdlib_rs::functions::get_chat_history(
            chat_id,
            before,
            0,
            (limit + usize::from(before != 0)) as i32,
            false,
            client_id,
        )
        .await?;
        let messages: Vec<_> = page
            .messages
            .into_iter()
            .flatten()
            .filter(|message| before == 0 || message.id < before)
            .take(limit)
            .collect();
        if !messages.is_empty() {
            return Ok(messages);
        }
    }
    Ok(Vec::new())
}

async fn load_initial_history(
    chat_id: i64,
    client_id: i32,
) -> Result<(Vec<ChatMessage>, bool), tdlib_rs::types::Error> {
    let mut messages = Vec::with_capacity(CHAT_HISTORY_LIMIT);
    let mut before = 0;
    while messages.len() < CHAT_HISTORY_LIMIT {
        let page = history_before(
            chat_id,
            before,
            CHAT_HISTORY_LIMIT - messages.len(),
            client_id,
        )
        .await?;
        let Some(oldest) = page.iter().map(|message| message.id).min() else {
            break;
        };
        before = oldest;
        messages.extend(page);
    }
    let has_older_messages = messages.len() == CHAT_HISTORY_LIMIT;
    let mut messages = map_history_messages(messages, client_id).await;
    messages.sort_by_key(|message| (message.date, message.id));
    Ok((messages, has_older_messages))
}

async fn history_after(
    chat_id: i64,
    after: i64,
    client_id: i32,
) -> Result<Vec<tdlib_rs::types::Message>, tdlib_rs::types::Error> {
    let limit = CHAT_HISTORY_LIMIT as i32;
    for _ in 0..2 {
        let tdlib_rs::enums::Messages::Messages(page) = tdlib_rs::functions::get_chat_history(
            chat_id,
            after,
            -limit,
            limit + 1,
            false,
            client_id,
        )
        .await?;
        let messages: Vec<_> = page
            .messages
            .into_iter()
            .rev()
            .flatten()
            .filter(|message| message.id > after)
            .take(CHAT_HISTORY_LIMIT)
            .collect();
        if !messages.is_empty() {
            return Ok(messages);
        }
    }
    Ok(Vec::new())
}

async fn load_history_page(
    chat_id: i64,
    boundary: i64,
    edge: HistoryEdge,
    request_id: u64,
    client_id: i32,
) -> BackendEvent {
    match tokio::time::timeout(HISTORY_TIMEOUT, async {
        let page = match edge {
            HistoryEdge::Older => {
                history_before(chat_id, boundary, CHAT_HISTORY_LIMIT, client_id).await?
            }
            HistoryEdge::Newer => history_after(chat_id, boundary, client_id).await?,
        };
        let mut messages = map_history_messages(page, client_id).await;
        messages.sort_by_key(|message| (message.date, message.id));
        Ok::<_, tdlib_rs::types::Error>(messages)
    })
    .await
    {
        Ok(Ok(messages)) => BackendEvent::HistoryPageLoaded {
            request_id,
            has_more: !messages.is_empty(),
            messages,
        },
        Ok(Err(error)) => BackendEvent::HistoryPageFailed {
            request_id,
            message: format!("Could not load messages (error {}).", error.code),
        },
        Err(_) => BackendEvent::HistoryPageFailed {
            request_id,
            message: "Loading messages timed out.".into(),
        },
    }
}

async fn resolve_sender_name(sender: mapping::MessageSenderReference, client_id: i32) -> String {
    match sender {
        mapping::MessageSenderReference::Outgoing => "You".into(),
        mapping::MessageSenderReference::User(user_id) => {
            match tdlib_rs::functions::get_user(user_id, client_id).await {
                Ok(tdlib_rs::enums::User::User(user)) => mapping::user_name(&user),
                Err(_) => "Unknown sender".into(),
            }
        }
        mapping::MessageSenderReference::Chat(sender_chat_id) => {
            match tdlib_rs::functions::get_chat(sender_chat_id, client_id).await {
                Ok(tdlib_rs::enums::Chat::Chat(chat)) => mapping::chat_title(&chat),
                Err(_) => "Unknown sender".into(),
            }
        }
    }
}

async fn load_pinned(
    chat_id: i64,
    request_id: u64,
    from: Option<i64>,
    client_id: i32,
) -> BackendEvent {
    use tdlib_rs::{enums, functions};
    if let Some(from) = from {
        let result = tokio::time::timeout(
            HISTORY_TIMEOUT,
            functions::search_chat_messages(
                chat_id,
                None,
                String::new(),
                None,
                from,
                0,
                24,
                Some(enums::SearchMessagesFilter::Pinned),
                client_id,
            ),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .map(mapping::pinned_page)
        .ok_or("Couldn't load pinned messages.");
        BackendEvent::PinnedPageLoaded {
            chat_id,
            request_id,
            result,
        }
    } else {
        let message = tokio::time::timeout(
            HISTORY_TIMEOUT,
            functions::get_chat_pinned_message(chat_id, client_id),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .map(|enums::Message::Message(message)| mapping::pinned_entry(message));
        BackendEvent::PinnedBannerLoaded {
            chat_id,
            request_id,
            message,
        }
    }
}

async fn perform_message_action(
    address: MessageAddress,
    request_id: u64,
    action: MessageAction,
    client_id: i32,
) -> BackendEvent {
    let MessageAddress {
        chat_id,
        message_id,
    } = address;
    let result = match action {
        MessageAction::Inspect => {
            let result =
                tdlib_rs::functions::get_message_properties(chat_id, message_id, client_id)
                    .await
                    .map(mapping::message_actions)
                    .map_err(|_| "Couldn't load message actions.".into());
            return BackendEvent::MessageActionsLoaded { request_id, result };
        }
        MessageAction::Pin(pinned) => {
            let change = async {
                if pinned {
                    tdlib_rs::functions::pin_chat_message(
                        chat_id, message_id, true, false, client_id,
                    )
                    .await
                } else {
                    tdlib_rs::functions::unpin_chat_message(chat_id, message_id, client_id).await
                }
            };
            let result = tokio::time::timeout(HISTORY_TIMEOUT, change)
                .await
                .ok()
                .and_then(Result::ok)
                .ok_or_else(|| "Telegram couldn't change the pinned message.".into());
            return BackendEvent::MessagePinFinished { request_id, result };
        }
        MessageAction::InspectReactions => {
            let result = tokio::time::timeout(HISTORY_TIMEOUT, async {
                let tdlib_rs::enums::User::User(user) =
                    tdlib_rs::functions::get_me(client_id).await?;
                tdlib_rs::functions::get_message_available_reactions(
                    chat_id, message_id, 7, client_id,
                )
                .await
                .map(|choices| mapping::reaction_choices(choices, user.is_premium))
            })
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or_else(|| "Couldn't load reactions.".into());
            return BackendEvent::ReactionChoicesLoaded { request_id, result };
        }
        MessageAction::SetReaction { kind, add } => {
            let kind = mapping::td_reaction(kind);
            let change = async {
                if add {
                    tdlib_rs::functions::add_message_reaction(
                        chat_id, message_id, kind, false, true, client_id,
                    )
                    .await
                } else {
                    tdlib_rs::functions::remove_message_reaction(
                        chat_id, message_id, kind, client_id,
                    )
                    .await
                }
            };
            let result = tokio::time::timeout(HISTORY_TIMEOUT, change)
                .await
                .ok()
                .and_then(Result::ok)
                .ok_or_else(|| "Telegram couldn't change the reaction.".into());
            return BackendEvent::ReactionFinished { request_id, result };
        }
        MessageAction::Edit(text) => {
            let content = mapping::input_text_content(text, false);
            tdlib_rs::functions::edit_message_text(chat_id, message_id, content, client_id)
                .await
                .map(|_| ())
                .or_else(|error| match error.message.as_str() {
                    "MESSAGE_NOT_MODIFIED" => Ok(()),
                    _ => Err("Telegram couldn't edit the message.".into()),
                })
        }
        MessageAction::Delete(scope) => tdlib_rs::functions::delete_messages(
            chat_id,
            vec![message_id],
            scope == DeleteScope::ForEveryone,
            client_id,
        )
        .await
        .map_err(|_| "Telegram couldn't delete the message.".into()),
    };
    BackendEvent::MessageMutationFinished { request_id, result }
}

async fn resolve_replies(chat_id: i64, message_ids: Vec<i64>, client_id: i32) -> BackendEvent {
    let previews =
        iced::futures::future::join_all(message_ids.into_iter().map(|message_id| async move {
            let preview = tokio::time::timeout(REPLY_LOOKUP_TIMEOUT, async {
                let tdlib_rs::enums::Message::Message(message) =
                    tdlib_rs::functions::get_replied_message(chat_id, message_id, client_id)
                        .await
                        .ok()?;
                let sender =
                    resolve_sender_name(mapping::message_sender(&message), client_id).await;
                Some(mapping::original_preview(&message, &sender))
            })
            .await
            .ok()
            .flatten();
            (message_id, preview)
        }))
        .await;
    BackendEvent::ReplyPreviewsLoaded { chat_id, previews }
}

async fn forward_message(
    from_chat_id: i64,
    message_id: i64,
    to_chat_id: i64,
    client_id: i32,
) -> Result<tdlib_rs::types::Message, &'static str> {
    const ERROR: &str = "Telegram couldn't forward the message to this chat.";
    let tdlib_rs::enums::MessageProperties::MessageProperties(properties) =
        tdlib_rs::functions::get_message_properties(from_chat_id, message_id, client_id)
            .await
            .map_err(|_| ERROR)?;
    if !properties.can_be_forwarded {
        return Err("This message can't be forwarded.");
    }
    let tdlib_rs::enums::Messages::Messages(messages) = tdlib_rs::functions::forward_messages(
        to_chat_id,
        None,
        from_chat_id,
        vec![message_id],
        None,
        false,
        false,
        client_id,
    )
    .await
    .map_err(|_| ERROR)?;
    messages.messages.into_iter().flatten().next().ok_or(ERROR)
}

async fn map_message(message: tdlib_rs::types::Message, client_id: i32) -> ChatMessage {
    let sender = resolve_sender_name(mapping::message_sender(&message), client_id).await;
    let origin_name = match message
        .forward_info
        .as_ref()
        .and_then(|forward| mapping::origin_sender(&forward.origin))
    {
        Some(origin) => Some(resolve_sender_name(origin, client_id).await),
        None => None,
    };
    mapping::chat_message(message, sender, origin_name)
}

async fn map_history_messages(
    messages: Vec<tdlib_rs::types::Message>,
    client_id: i32,
) -> Vec<ChatMessage> {
    let mut sender_names: HashMap<mapping::MessageSenderReference, String> = HashMap::new();
    let mut mapped_messages = Vec::with_capacity(messages.len());
    for message in messages {
        let sender_name = cached_sender_name(
            mapping::message_sender(&message),
            client_id,
            &mut sender_names,
        )
        .await;
        let origin_name = match message
            .forward_info
            .as_ref()
            .and_then(|forward| mapping::origin_sender(&forward.origin))
        {
            Some(origin) => Some(cached_sender_name(origin, client_id, &mut sender_names).await),
            None => None,
        };
        mapped_messages.push(mapping::chat_message(message, sender_name, origin_name));
    }
    mapped_messages
}

async fn cached_sender_name(
    sender: mapping::MessageSenderReference,
    client_id: i32,
    names: &mut HashMap<mapping::MessageSenderReference, String>,
) -> String {
    if let Some(name) = names.get(&sender) {
        return name.clone();
    }
    let name = resolve_sender_name(sender, client_id).await;
    if names.len() < SENDER_NAME_CACHE_LIMIT {
        names.insert(sender, name.clone());
    }
    name
}

async fn load_chat_page(
    query: ChatPageQuery,
    client_id: i32,
    account_user_id: Option<i64>,
) -> BackendEvent {
    match tokio::time::timeout(
        CHAT_PAGE_TIMEOUT,
        read_chat_page(query, client_id, account_user_id),
    )
    .await
    {
        Ok(Ok(event)) => event,
        Ok(Err(error)) => BackendEvent::ChatPageFailed {
            request_id: query.request_id,
            message: format!("Could not load chats (error {}).", error.code),
        },
        Err(_) => BackendEvent::ChatPageFailed {
            request_id: query.request_id,
            message: "Loading chats timed out.".into(),
        },
    }
}

async fn read_chat_page(
    query: ChatPageQuery,
    client_id: i32,
    account_user_id: Option<i64>,
) -> Result<BackendEvent, tdlib_rs::types::Error> {
    let list = mapping::td_chat_list(query.list);
    // TDLib's offset-free snapshot provides IDs only. Hydrate just the
    // requested range. Keep a lookahead to avoid requesting an already cached
    // page from the server after scrolling back to it.
    let end = query.offset.saturating_add(query.limit).saturating_add(1);
    let limit = i32::try_from(end).unwrap_or(i32::MAX);
    let cached_ids = |limit| tdlib_rs::functions::get_chats(Some(list.clone()), limit, client_id);
    let tdlib_rs::enums::Chats::Chats(mut snapshot) = cached_ids(limit).await?;
    let mut reached_end = false;
    let mut range = chat_page_range(query, &snapshot.chat_ids);
    let requested = i32::try_from(range.start.saturating_add(query.limit).saturating_add(1))
        .unwrap_or(i32::MAX);
    if query.load_missing && requested as usize > snapshot.chat_ids.len() {
        let missing = (requested as usize - snapshot.chat_ids.len()).min(query.limit);
        match tdlib_rs::functions::load_chats(Some(list.clone()), missing as i32, client_id).await {
            Ok(()) => {}
            Err(error) if error.code == 404 => reached_end = true,
            Err(error) => return Err(error),
        }
        let tdlib_rs::enums::Chats::Chats(current) = cached_ids(requested).await?;
        snapshot = current;
        range = chat_page_range(query, &snapshot.chat_ids);
    }
    // A snapshot may shrink while a page is requested. Clamp to what exists.
    let offset = range.start.min(snapshot.chat_ids.len());
    let next_offset = range.end.min(snapshot.chat_ids.len());
    if query.load_missing && !reached_end && next_offset == offset {
        return Ok(BackendEvent::ChatPageFailed {
            request_id: query.request_id,
            message: "Telegram did not return the requested chat page.".into(),
        });
    }
    let has_more = next_offset < snapshot.chat_ids.len() || (query.load_missing && !reached_end);
    let mut chats = Vec::with_capacity(next_offset - offset);
    for &chat_id in &snapshot.chat_ids[offset..next_offset] {
        let tdlib_rs::enums::Chat::Chat(chat) =
            tdlib_rs::functions::get_chat(chat_id, client_id).await?;
        if let Some(chat) = mapping::chat(&chat, account_user_id, &list) {
            chats.push(chat);
        }
    }
    Ok(BackendEvent::ChatPageLoaded {
        request_id: query.request_id,
        offset,
        next_offset,
        next_after: next_offset
            .checked_sub(1)
            .map(|last| snapshot.chat_ids[last]),
        has_more,
        chats,
    })
}

async fn load_open_history(
    chat_id: i64,
    request_id: u64,
    client_id: i32,
    started: Instant,
) -> BackendEvent {
    let result =
        tokio::time::timeout(HISTORY_TIMEOUT, load_initial_history(chat_id, client_id)).await;
    tracing::debug!(
        target: "tg_desktop_rs::perf", event = "backend_open_finish",
        elapsed_us = started.elapsed().as_micros() as u64,
        ok = matches!(&result, Ok(Ok(_))),
    );
    match result {
        Ok(Ok((messages, has_older_messages))) => BackendEvent::ChatHistoryLoaded {
            chat_id,
            request_id,
            messages,
            has_older_messages,
        },
        Ok(Err(error)) => BackendEvent::ChatHistoryError {
            chat_id,
            request_id,
            message: format!("Could not load chat history (error {}).", error.code),
        },
        Err(_) => BackendEvent::ChatHistoryError {
            chat_id,
            request_id,
            message: "Loading chat history timed out.".into(),
        },
    }
}

fn use_local_message_ids(
    chat_id: i64,
    messages: &mut [ChatMessage],
    pending_ids: &HashMap<(i64, i64), i64>,
) {
    for message in messages {
        if let Some(id) = pending_ids.get(&(chat_id, message.id)) {
            message.id = *id;
        }
    }
}

async fn refresh_send_permissions(
    chat_id: i64,
    client_id: i32,
    account_user_id: Option<i64>,
) -> (
    Option<tdlib_rs::enums::ChatType>,
    SendPermissions,
    Option<crate::domain::ChatSummary>,
) {
    use tdlib_rs::{enums, functions};

    tokio::time::timeout(INITIALIZATION_TIMEOUT, async {
        let Ok(enums::Chat::Chat(chat)) = functions::get_chat(chat_id, client_id).await else {
            return (None, SendPermissions::default(), None);
        };
        let summary = mapping::chat_summary(&chat, account_user_id, 0);
        let permissions = match &chat.r#type {
            enums::ChatType::Private(peer) => {
                let allowed = chat.block_list.is_none()
                    && matches!(
                        functions::can_send_message_to_user(peer.user_id, true, client_id).await,
                        Ok(enums::CanSendMessageToUserResult::Ok)
                    );
                SendPermissions {
                    text: allowed,
                    documents: allowed,
                    photos: allowed,
                    stickers: allowed,
                    voice: allowed,
                }
            }
            enums::ChatType::BasicGroup(peer) => {
                match functions::get_basic_group(peer.basic_group_id, client_id).await {
                    Ok(enums::BasicGroup::BasicGroup(group)) if group.is_active => {
                        mapping::group_send_permissions(&group.status, false, &chat.permissions)
                    }
                    _ => SendPermissions::default(),
                }
            }
            enums::ChatType::Supergroup(peer) => {
                match functions::get_supergroup(peer.supergroup_id, client_id).await {
                    Ok(enums::Supergroup::Supergroup(group)) => mapping::group_send_permissions(
                        &group.status,
                        peer.is_channel,
                        &chat.permissions,
                    ),
                    _ => SendPermissions::default(),
                }
            }
            enums::ChatType::Secret(_) => SendPermissions::default(),
        };
        (Some(chat.r#type), permissions, Some(summary))
    })
    .await
    .unwrap_or_default()
}

fn chat_page_range(query: ChatPageQuery, ids: &[i64]) -> std::ops::Range<usize> {
    let offset = match query.anchor {
        Some(ChatPageAnchor::Before(anchor)) => {
            if let Some(end) = ids.iter().position(|&id| id == anchor) {
                return end.saturating_sub(query.limit)..end;
            }
            query.offset
        }
        Some(ChatPageAnchor::After(anchor)) => ids
            .iter()
            .position(|&id| id == anchor)
            .map_or(query.offset, |position| query.offset.min(position + 1)),
        None => query.offset,
    };
    offset..offset.saturating_add(query.limit)
}

async fn load_media_preview(
    client_id: i32,
    source: MediaSource,
    avatar: bool,
) -> Option<MediaPixels> {
    match source {
        MediaSource::InlineJpeg(encoded) => tokio::task::spawn_blocking(move || {
            decode_thumbnail(
                BASE64_STANDARD.decode(encoded.as_bytes()).ok()?,
                MediaFormat::Jpeg,
                avatar,
            )
        })
        .await
        .ok()?,
        MediaSource::Thumbnail { id, format } => {
            let result = tokio::time::timeout(
                MEDIA_DOWNLOAD_TIMEOUT,
                tdlib_rs::functions::download_file(
                    id,
                    1,
                    0,
                    MEDIA_MAX_FILE_BYTES as i64,
                    true,
                    client_id,
                ),
            )
            .await;
            let file = match result {
                Ok(Ok(file)) => file,
                Ok(Err(_)) => return None,
                Err(_) => {
                    let _ = tokio::time::timeout(
                        MEDIA_DOWNLOAD_TIMEOUT,
                        tdlib_rs::functions::cancel_download_file(id, false, client_id),
                    )
                    .await;
                    return None;
                }
            };
            let path = mapping::completed_thumbnail_path(file)?;
            tokio::task::spawn_blocking(move || {
                let mut bytes = Vec::new();
                std::fs::File::open(path)
                    .ok()?
                    .take(MEDIA_MAX_FILE_BYTES + 1)
                    .read_to_end(&mut bytes)
                    .ok()?;
                decode_thumbnail(bytes, format, avatar)
            })
            .await
            .ok()?
        }
    }
}

fn decode_thumbnail(bytes: Vec<u8>, format: MediaFormat, avatar: bool) -> Option<MediaPixels> {
    if bytes.len() as u64 > MEDIA_MAX_FILE_BYTES {
        return None;
    }
    let format = match format {
        MediaFormat::Jpeg => image::ImageFormat::Jpeg,
        MediaFormat::Webp => image::ImageFormat::WebP,
    };
    let pixels = decode_raster(
        Cursor::new(bytes),
        format,
        if avatar { 160 } else { MEDIA_MAX_EDGE },
        4 * 1024 * 1024,
    )?;
    Some(media_pixels(if avatar {
        circular_avatar(pixels)
    } else {
        let mut rgba = pixels.into_rgba8();
        round_thumbnail_corners(&mut rgba);
        rgba
    }))
}

fn round_thumbnail_corners(image: &mut image::RgbaImage) {
    let (width, height) = image.dimensions();
    let radius = (width.max(height) as f32 * 0.04).min(width.min(height) as f32 / 2.0);
    for y in 0..radius.ceil() as u32 {
        for x in 0..radius.ceil() as u32 {
            let distance = (radius - x as f32 - 0.5).hypot(radius - y as f32 - 0.5);
            let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
            for (x, y) in [
                (x, y),
                (width - 1 - x, y),
                (x, height - 1 - y),
                (width - 1 - x, height - 1 - y),
            ] {
                let alpha = &mut image.get_pixel_mut(x, y).0[3];
                *alpha = (f32::from(*alpha) * coverage).round() as u8;
            }
        }
    }
}

fn circular_avatar(image: image::DynamicImage) -> image::RgbaImage {
    const EDGE: u32 = 64;
    let mut image = image
        .resize_to_fill(EDGE, EDGE, image::imageops::FilterType::Triangle)
        .into_rgba8();
    let radius = EDGE as f32 / 2.0;
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let distance = (x as f32 + 0.5 - radius).hypot(y as f32 + 0.5 - radius);
        let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
        pixel.0[3] = (f32::from(pixel.0[3]) * coverage).round() as u8;
    }
    image
}

fn decode_raster(
    input: impl BufRead + Seek,
    format: image::ImageFormat,
    max_edge: u32,
    max_bytes: u64,
) -> Option<image::DynamicImage> {
    let mut reader = image::ImageReader::with_format(input, format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(max_edge);
    limits.max_image_height = Some(max_edge);
    limits.max_alloc = Some(max_bytes);
    reader.limits(limits);
    reader.decode().ok()
}

fn media_pixels(rgba: image::RgbaImage) -> MediaPixels {
    MediaPixels {
        width: rgba.width(),
        height: rgba.height(),
        rgba: Arc::new(rgba.into_raw()),
    }
}

async fn open_media(
    client_id: i32,
    request_id: u64,
    address: MessageAddress,
    source: MediaViewSource,
    mut controls: watch::Receiver<VideoControls>,
    frames: Option<watch::Sender<VideoUpdate>>,
    events: &mpsc::Sender<BackendEvent>,
) -> Result<Option<MediaPixels>, &'static str> {
    let (file_id, limit) = match source {
        MediaViewSource::Photo {
            file_id: Some(file_id),
        } => (file_id, VIEW_PHOTO_MAX_BYTES),
        MediaViewSource::Photo { file_id: None } => {
            return Err("A larger photo is unavailable.");
        }
        MediaViewSource::Video { file_id } | MediaViewSource::Voice { file_id } => (file_id, 0),
    };
    let voice_player = if matches!(source, MediaViewSource::Voice { .. }) {
        Some(
            tokio::task::spawn_blocking(|| executable_on_path("mpv"))
                .await
                .ok()
                .flatten()
                .ok_or("Install mpv to play voice messages.")?,
        )
    } else {
        None
    };
    if controls.has_changed().is_err() {
        return Err("Opening cancelled.");
    }
    let downloaded = tokio::select! {
        biased;
        _ = async { while controls.changed().await.is_ok() {} } => Err("Opening cancelled."),
        result = download_file(client_id, file_id, limit, |progress| {
            let DownloadProgress { downloaded, total } = progress;
            let _ = events.try_send(BackendEvent::MediaViewProgress {
                request_id,
                progress: MediaViewProgress::Downloading { downloaded, total },
            });
        }) => result,
    };
    if downloaded.is_err() {
        let _ = tokio::time::timeout(
            Duration::from_secs(1),
            tdlib_rs::functions::cancel_download_file(file_id, false, client_id),
        )
        .await;
    }
    let path = downloaded?;
    if controls.has_changed().is_err() {
        return Err("Opening cancelled.");
    }
    if let Some(executable) = voice_player {
        return play_voice(
            executable, path, controls, client_id, request_id, address, events,
        )
        .await
        .map(|()| None);
    }
    if matches!(source, MediaViewSource::Video { .. }) {
        let frames = frames.ok_or("The video viewer is unavailable.")?;
        return tokio::task::spawn_blocking(move || player::play_video(&path, controls, frames))
            .await
            .map_err(|_| "Could not play this video.")?
            .map_err(|error| error.message())
            .map(|()| None);
    }
    tokio::task::spawn_blocking(move || {
        let file = std::fs::File::open(path).ok()?;
        if file.metadata().ok()?.len() > VIEW_PHOTO_MAX_BYTES {
            return None;
        }
        decode_raster(
            BufReader::new(file),
            image::ImageFormat::Jpeg,
            VIEW_PHOTO_MAX_EDGE,
            32 * 1024 * 1024,
        )
        .map(|image| media_pixels(image.into_rgba8()))
    })
    .await
    .ok()
    .flatten()
    .map(Some)
    .ok_or("Could not display this photo.")
}

async fn play_voice(
    executable: PathBuf,
    path: PathBuf,
    cancel: watch::Receiver<VideoControls>,
    client_id: i32,
    request_id: u64,
    address: MessageAddress,
    events: &mpsc::Sender<BackendEvent>,
) -> Result<(), &'static str> {
    let (output_sender, output) = oneshot::channel();
    let player_cancel = cancel.clone();
    let playback = tokio::task::spawn_blocking(move || {
        if player_cancel.has_changed().is_err() {
            return Ok(());
        }
        let mut child = start_voice_player(&executable, &path)?;
        let _ = output_sender.send(child.stdout.take());
        wait_voice_player(&mut child, || player_cancel.has_changed().is_err())
    });
    if let Ok(Some(output)) = output.await
        && tokio::task::spawn_blocking(move || voice_playback_started(output))
            .await
            .unwrap_or_default()
        && cancel.has_changed().is_ok()
    {
        let _ = events.try_send(BackendEvent::MediaViewProgress {
            request_id,
            progress: MediaViewProgress::Playing,
        });
        let _ = tokio::time::timeout(
            Duration::from_secs(1),
            tdlib_rs::functions::open_message_content(
                address.chat_id,
                address.message_id,
                client_id,
            ),
        )
        .await;
    }
    playback.await.map_err(|_| "Could not monitor mpv.")?
}

fn wait_voice_player(
    child: &mut std::process::Child,
    cancelled: impl Fn() -> bool,
) -> Result<(), &'static str> {
    loop {
        if cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(());
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err("mpv could not play this voice message."),
            Ok(None) => thread::sleep(Duration::from_millis(60)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Could not monitor mpv.");
            }
        }
    }
}

const VOICE_PLAYBACK_STARTED: &str = "TG_AUDIO_STARTED";

fn voice_playback_started(output: impl Read) -> bool {
    BufReader::new(output.take(64 * 1024))
        .lines()
        .map_while(Result::ok)
        .any(|line| line.trim() == VOICE_PLAYBACK_STARTED)
}

fn start_voice_player(executable: &Path, path: &Path) -> Result<std::process::Child, &'static str> {
    if !path.is_absolute() {
        return Err("The media file is unavailable.");
    }
    Command::new(executable)
        .args([
            "--no-config",
            "--load-scripts=no",
            "--ytdl=no",
            "--access-references=no",
            "--force-window=no",
            "--keep-open=no",
            "--no-video",
            "--vo=null",
            "--no-input-terminal",
            "--audio-file-auto=no",
            "--msg-level=all=no,term-msg=info",
        ])
        .arg(format!(
            "--term-playing-msg=${{?audio-out-params:{VOICE_PLAYBACK_STARTED}}}"
        ))
        .arg("--")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Could not start mpv.")
}

async fn download_file(
    client_id: i32,
    file_id: i32,
    limit: u64,
    mut report_progress: impl FnMut(DownloadProgress),
) -> Result<PathBuf, &'static str> {
    use tdlib_rs::functions::{download_file, get_file};

    let unavailable = "Could not download this media.";
    let mut file = tokio::time::timeout(
        MEDIA_DOWNLOAD_TIMEOUT,
        download_file(file_id, 16, 0, limit as i64, false, client_id),
    )
    .await
    .map_err(|_| unavailable)?
    .map_err(|_| unavailable)?;
    let mut last_progress = None;
    let mut last_change = Instant::now();
    loop {
        let (progress, path) = mapping::download_file_status(file, limit)?;
        if let Some(path) = path {
            return Ok(path.into());
        }
        if last_progress != Some(progress) {
            last_progress = Some(progress);
            last_change = Instant::now();
            report_progress(progress);
        } else if last_change.elapsed() >= Duration::from_secs(45) {
            return Err("The media download stalled.");
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
        file = tokio::time::timeout(MEDIA_DOWNLOAD_TIMEOUT, get_file(file_id, client_id))
            .await
            .map_err(|_| unavailable)?
            .map_err(|_| unavailable)?;
    }
}

async fn download_document(
    client_id: i32,
    request_id: u64,
    address: MessageAddress,
    file_id: i32,
    mut cancel: watch::Receiver<()>,
    events: &mpsc::Sender<BackendEvent>,
) -> Result<(), &'static str> {
    let unavailable = "This document is unavailable.";
    let message = tokio::select! {
        biased;
        _ = cancel.changed() => return Err("Download cancelled."),
        result = tokio::time::timeout(MEDIA_DOWNLOAD_TIMEOUT,
            tdlib_rs::functions::get_message(address.chat_id, address.message_id, client_id)
        ) => result.map_err(|_| unavailable)?.map_err(|_| unavailable)?,
    };
    let document = mapping::document_for_save(message, file_id)
        .ok_or("This document can no longer be saved.")?;
    let downloaded = tokio::select! {
        biased;
        _ = cancel.changed() => Err("Download cancelled."),
        result = download_file(client_id, file_id, 0, |progress| {
            let _ = events.try_send(BackendEvent::DocumentProgress { request_id, progress });
        }) => result,
    };
    if downloaded.is_err() {
        let _ = tokio::time::timeout(
            Duration::from_secs(1),
            tdlib_rs::functions::cancel_download_file(file_id, false, client_id),
        )
        .await;
    }
    let source = downloaded?;
    tokio::task::spawn_blocking(move || {
        let directory = dirs::download_dir()
            .or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
            .ok_or("No downloads directory is available.")?;
        save_document(&directory, &source, &document.name, &cancel)
    })
    .await
    .map_err(|_| "Could not save the document.")?
}

fn save_document(
    directory: &Path,
    source: &Path,
    name: &str,
    cancel: &watch::Receiver<()>,
) -> Result<(), &'static str> {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    let name = match name {
        "." | ".." | "" => "Document",
        name => name,
    };
    let name = Path::new(name);
    let error = "Could not save the document in Downloads.";
    let cancelled = "Download cancelled.";
    let nonce = NEXT_SUBSCRIPTION_ID.fetch_add(1, Ordering::Relaxed);
    let temporary = directory.join(format!(".tg-download-{}-{nonce}", std::process::id()));
    if cancel.has_changed().is_err() {
        return Err(cancelled);
    }
    std::fs::create_dir_all(directory).map_err(|_| error)?;
    let mut source = std::fs::File::open(source).map_err(|_| error)?;
    let mut output = std::fs::File::create_new(&temporary).map_err(|_| error)?;
    let result = (|| {
        let mut buffer = vec![0; 64 * 1024];
        loop {
            if cancel.has_changed().is_err() {
                return Err(cancelled);
            }
            let count = source.read(&mut buffer).map_err(|_| error)?;
            if count == 0 {
                break;
            }
            output.write_all(&buffer[..count]).map_err(|_| error)?;
        }
        drop(output);
        let stem = name
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("Document");
        let extension = name.extension().and_then(|value| value.to_str());
        for index in 0..1000 {
            if cancel.has_changed().is_err() {
                return Err(cancelled);
            }
            let target = if index == 0 {
                directory.join(name)
            } else if let Some(extension) = extension {
                directory.join(format!("{stem} ({index}).{extension}"))
            } else {
                directory.join(format!("{stem} ({index})"))
            };
            match std::fs::hard_link(&temporary, target) {
                Ok(()) => return Ok(()),
                Err(cause) if cause.kind() == io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(error),
            }
        }
        Err(error)
    })();
    let _ = std::fs::remove_file(temporary);
    result
}

async fn load_video_preview(
    client_id: i32,
    source: VideoPreviewSource,
    mut cancel: watch::Receiver<()>,
) -> Vec<MediaPixels> {
    let Ok(Some(ffmpeg)) = tokio::task::spawn_blocking(ffmpeg_path).await else {
        return Vec::new();
    };
    for (id, limit) in [
        (source.animated_thumbnail, VIDEO_PREVIEW_THUMBNAIL_BYTES),
        (source.video_file, VIDEO_PREVIEW_PREFIX_BYTES),
    ] {
        let Some(id) = id else { continue };
        let Some((path, bytes, complete)) =
            download_video_prefix(client_id, id, limit, &mut cancel).await
        else {
            continue;
        };
        let cancel_decode = cancel.clone();
        let result = tokio::task::spawn_blocking(move || {
            let (width, height) = video_frame_size(source.width, source.height);
            decode_video_preview(
                ffmpeg,
                Path::new(&path),
                bytes,
                complete,
                (width, height),
                &cancel_decode,
            )
        })
        .await;
        if let Ok(Some(frames)) = result
            && frames.len() > 1
            && cancel.has_changed().is_ok()
        {
            return frames;
        }
    }
    Vec::new()
}

fn ffmpeg_path() -> Option<&'static Path> {
    static FFMPEG: OnceLock<Option<PathBuf>> = OnceLock::new();
    FFMPEG
        .get_or_init(|| executable_on_path("ffmpeg"))
        .as_deref()
}

pub(super) fn executable_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let executable = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&path)
        .map(|directory| directory.join(&executable))
        .find(|candidate| candidate.is_file())
}

async fn download_video_prefix(
    client_id: i32,
    id: i32,
    limit: u64,
    cancel: &mut watch::Receiver<()>,
) -> Option<(String, u64, bool)> {
    use tdlib_rs::functions::{cancel_download_file, download_file, get_file};

    if cancel.has_changed().is_err() {
        return None;
    }
    let result = tokio::select! {
        biased;
        _ = cancel.changed() => None,
        result = tokio::time::timeout(
            VIDEO_PREVIEW_DOWNLOAD_TIMEOUT,
            download_file(id, 1, 0, limit as i64, true, client_id),
        ) => result.ok().and_then(Result::ok),
    };
    if result.is_none() || cancel.has_changed().is_err() {
        let _ = tokio::time::timeout(
            Duration::from_secs(1),
            cancel_download_file(id, false, client_id),
        )
        .await;
    }
    if cancel.has_changed().is_err() {
        return None;
    }
    let file = match result {
        Some(file) => file,
        None => tokio::time::timeout(Duration::from_secs(1), get_file(id, client_id))
            .await
            .ok()?
            .ok()?,
    };
    mapping::video_prefix(file, limit)
}

fn video_frame_size(width: u32, height: u32) -> (u32, u32) {
    let largest = u64::from(width.max(height).max(1));
    let scale = |edge| {
        let scaled = (u64::from(edge) * u64::from(VIDEO_PREVIEW_EDGE) / largest) as u32;
        (scaled & !1).max(2)
    };
    (scale(width), scale(height))
}

fn decode_video_preview(
    ffmpeg: &Path,
    path: &Path,
    bytes: u64,
    complete: bool,
    (width, height): (u32, u32),
    cancel: &watch::Receiver<()>,
) -> Option<Vec<MediaPixels>> {
    if cancel.has_changed().is_err() {
        return None;
    }
    let input = (!complete)
        .then(|| std::fs::File::open(path))
        .transpose()
        .ok()?;
    let filter = format!(
        "fps={VIDEO_PREVIEW_FPS},scale={width}:{height}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,setsar=1"
    );
    let mut child = Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-max_alloc",
            "33554432",
            "-threads",
            "1",
            "-filter_threads",
            "1",
            "-max_pixels",
            "8294400",
            "-protocol_whitelist",
            if complete { "file,pipe" } else { "pipe" },
            "-format_whitelist",
            "mov,matroska,webm",
        ])
        .arg("-i")
        .arg(if complete {
            path.as_os_str()
        } else {
            std::ffi::OsStr::new("pipe:0")
        })
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            &filter,
            "-frames:v",
        ])
        .arg(VIDEO_PREVIEW_FRAMES.to_string())
        .args([
            "-threads", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1",
        ])
        .stdin(if complete {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdin = child.stdin.take();
    let mut stdout = child.stdout.take();
    thread::scope(|scope| {
        let writer = scope.spawn(move || {
            if let (Some(file), Some(mut stdin)) = (input, stdin) {
                let _ = std::io::copy(&mut file.take(bytes), &mut stdin);
            }
        });
        let reader = scope.spawn(move || {
            let Some(stdout) = &mut stdout else {
                return Vec::new();
            };
            let mut frames = Vec::new();
            for _ in 0..VIDEO_PREVIEW_FRAMES {
                let mut rgba = vec![0; (width * height * 4) as usize];
                if stdout.read_exact(&mut rgba).is_err() {
                    break;
                }
                frames.push(MediaPixels {
                    width,
                    height,
                    rgba: Arc::new(rgba),
                });
            }
            frames
        });
        let deadline = Instant::now() + VIDEO_PREVIEW_DECODE_TIMEOUT;
        let completed = loop {
            if cancel.has_changed().is_err() || Instant::now() >= deadline {
                break false;
            }
            match child.try_wait() {
                Ok(Some(_)) => break true,
                Err(_) => break false,
                Ok(None) => thread::sleep(Duration::from_millis(10)),
            }
        };
        if !completed {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = writer.join();
        let frames = reader.join().ok()?;
        (completed && cancel.has_changed().is_ok()).then_some(frames)
    })
}

async fn configure_tdlib(
    client_id: i32,
    use_test_dc: bool,
    credentials: Option<&(i32, String)>,
    data_dir: &std::path::Path,
) -> Option<&'static str> {
    let Some((api_id, api_hash)) = credentials else {
        warn!("TG_API_ID and TG_API_HASH are required to initialize TDLib");
        return Some("Set TG_API_ID and TG_API_HASH in .env, then restart the app.");
    };

    info!("sending TDLib initialization parameters");
    let database_directory = data_dir.to_string_lossy().into_owned();
    match tokio::time::timeout(
        INITIALIZATION_TIMEOUT,
        tdlib_rs::functions::set_tdlib_parameters(
            use_test_dc,
            database_directory,
            String::new(),
            String::new(),
            false,
            false,
            false,
            false,
            *api_id,
            api_hash.clone(),
            "en".into(),
            "tg-desktop-rs".into(),
            String::new(),
            env!("CARGO_PKG_VERSION").into(),
            client_id,
        ),
    )
    .await
    {
        Ok(Ok(())) => {
            info!("TDLib accepted its initialization parameters");
            None
        }
        Ok(Err(error)) => {
            error!(
                code = error.code,
                "TDLib rejected its initialization parameters"
            );
            Some(
                "Telegram rejected its initialization parameters. Check the API credentials and test server setting.",
            )
        }
        Err(_) => {
            error!("TDLib did not respond to initialization parameters within 10 seconds");
            Some(
                "Telegram initialization timed out after 10 seconds. Check your connection, then restart the app.",
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_documents_sanitizes_names_and_preserves_existing_files() {
        let nonce = NEXT_SUBSCRIPTION_ID.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("tg-doc-save-test-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("source");
        let downloads = root.join("Downloads");
        std::fs::write(&source, b"new contents").unwrap();
        std::fs::create_dir(&downloads).unwrap();
        std::fs::write(downloads.join("report.txt"), b"original contents").unwrap();
        let (cancel, cancellation) = watch::channel(());
        save_document(&downloads, &source, "../report.txt", &cancellation).unwrap();
        assert_eq!(
            std::fs::read(downloads.join("report.txt")).unwrap(),
            b"original contents"
        );
        assert_eq!(
            std::fs::read(downloads.join("report (1).txt")).unwrap(),
            b"new contents"
        );
        drop(cancel);
        assert!(save_document(&downloads, &source, "report.txt", &cancellation).is_err());
        assert_eq!(std::fs::read_dir(&downloads).unwrap().count(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires system ffmpeg for a generated MP4 fixture"]
    fn video_decoder_reads_a_bounded_loop_from_complete_and_partial_mp4() {
        use std::io::Write;

        let ffmpeg = ffmpeg_path().unwrap();
        let fixture = Command::new(ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=160x90:rate=12",
                "-t",
                "4",
                "-c:v",
                "mpeg4",
                "-g",
                "12",
                "-movflags",
                "+frag_keyframe+empty_moov",
                "-f",
                "mp4",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(fixture.status.success());
        let path = std::env::temp_dir().join(format!("tg-preview-{}.mp4", std::process::id()));
        std::fs::File::create_new(&path)
            .unwrap()
            .write_all(&fixture.stdout)
            .unwrap();
        let (sender, cancel) = watch::channel(());
        let size = video_frame_size(1000, 550);
        assert_eq!(size, (192, 104));
        let complete = decode_video_preview(
            ffmpeg,
            &path,
            fixture.stdout.len() as u64,
            true,
            size,
            &cancel,
        );
        let partial = decode_video_preview(
            ffmpeg,
            &path,
            (fixture.stdout.len() * 3 / 4) as u64,
            false,
            size,
            &cancel,
        );
        drop(sender);
        let cancelled = decode_video_preview(
            ffmpeg,
            &path,
            fixture.stdout.len() as u64,
            true,
            size,
            &cancel,
        );
        std::fs::remove_file(path).unwrap();

        let complete = complete.unwrap();
        assert_eq!(complete.len(), VIDEO_PREVIEW_FRAMES);
        let partial = partial.unwrap();
        assert!(partial.len() > 1 && partial.len() <= VIDEO_PREVIEW_FRAMES);
        for frames in [complete, partial] {
            assert_eq!((frames[0].width, frames[0].height), size);
            assert_ne!(frames[0].rgba, frames[1].rgba);
        }
        assert!(cancelled.is_none());
    }

    #[test]
    fn avatars_are_small_rgba_images_with_transparent_corners() {
        let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            160,
            160,
            image::Rgba([255, 0, 0, 255]),
        ));
        let avatar = circular_avatar(image);
        assert_eq!(avatar.dimensions(), (64, 64));
        assert_eq!(avatar.get_pixel(0, 0).0[3], 0);
        assert_eq!(avatar.get_pixel(32, 32).0, [255, 0, 0, 255]);
    }

    #[test]
    fn thumbnail_decode_limits_file_bytes_and_image_dimensions() {
        fn jpeg(width: u32) -> Vec<u8> {
            let mut encoded = Vec::new();
            image::codecs::jpeg::JpegEncoder::new(&mut encoded)
                .encode(
                    &vec![128; width as usize * 3],
                    width,
                    1,
                    image::ExtendedColorType::Rgb8,
                )
                .unwrap();
            encoded
        }
        let pixels = decode_thumbnail(jpeg(32), MediaFormat::Jpeg, false).unwrap();
        assert_eq!(
            (pixels.width, pixels.height, pixels.rgba.len()),
            (32, 1, 128)
        );
        assert!(decode_thumbnail(jpeg(MEDIA_MAX_EDGE + 1), MediaFormat::Jpeg, false).is_none());
        assert!(
            decode_thumbnail(
                vec![0; MEDIA_MAX_FILE_BYTES as usize + 1],
                MediaFormat::Webp,
                false
            )
            .is_none()
        );
    }
}
