//! Software video playback for the application media viewer.

use std::{
    ffi::{CStr, CString, c_char, c_void},
    path::Path,
    ptr::{self, NonNull},
    sync::Arc,
    time::{Duration, Instant},
};

use libmpv2_sys as mpv;
use mpv::{
    mpv_event_id_MPV_EVENT_END_FILE as END_FILE, mpv_event_id_MPV_EVENT_NONE as NO_EVENT,
    mpv_event_id_MPV_EVENT_SHUTDOWN as SHUTDOWN,
    mpv_event_id_MPV_EVENT_VIDEO_RECONFIG as VIDEO_RECONFIG,
    mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE as API_TYPE,
    mpv_render_param_type_MPV_RENDER_PARAM_INVALID as END_PARAMS,
    mpv_render_param_type_MPV_RENDER_PARAM_SW_FORMAT as SW_FORMAT,
    mpv_render_param_type_MPV_RENDER_PARAM_SW_POINTER as SW_POINTER,
    mpv_render_param_type_MPV_RENDER_PARAM_SW_SIZE as SW_SIZE,
    mpv_render_param_type_MPV_RENDER_PARAM_SW_STRIDE as SW_STRIDE,
};
use tokio::sync::watch;

use crate::domain::{MediaPixels, VideoControls, VideoTimeline, VideoUpdate};

const MAX_EDGE: u32 = 640;
const TIMELINE_INTERVAL: Duration = Duration::from_millis(100);
const START_TIMEOUT: Duration = Duration::from_secs(10);
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum PlaybackError {
    #[cfg(target_os = "linux")]
    #[error("libmpv could not be loaded")]
    LibraryUnavailable,
    #[error("Invalid video path")]
    InvalidPath,
    #[error("Video playback failed")]
    Failed,
    #[error("libmpv returned error {0}")]
    Api(i32),
}

impl PlaybackError {
    pub(super) fn message(&self) -> &'static str {
        match self {
            #[cfg(target_os = "linux")]
            Self::LibraryUnavailable => "Install libmpv to play videos.",
            Self::InvalidPath => "The video file is unavailable.",
            Self::Failed | Self::Api(_) => "Could not play this video.",
        }
    }
}

// Keep libmpv and its codec libraries out of the normal Linux startup path.
macro_rules! mpv_api {
    ($($name:ident($($arg:ty),* $(,)?) $(-> $ret:ty)?;)*) => {
        struct Api {
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            #[cfg(target_os = "linux")]
            _library: Library,
        }

        impl Api {
            fn load() -> Result<Self, PlaybackError> {
                #[cfg(target_os = "linux")]
                {
                    let library = Library::open()?;
                    Ok(Self {
                        $($name: {
                            let symbol = CStr::from_bytes_with_nul(
                                concat!(stringify!($name), "\0").as_bytes()
                            ).map_err(|_| PlaybackError::LibraryUnavailable)?;
                            let ptr = library.symbol(symbol)?;
                            // SAFETY: The named symbol has the libmpv C signature
                            // below, and the table owns the library for its lifetime.
                            unsafe {
                                std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(ptr.as_ptr())
                            }
                        },)*
                        _library: library,
                    })
                }
                #[cfg(not(target_os = "linux"))]
                Ok(Self { $($name: mpv::$name,)* })
            }
        }
    };
}

mpv_api! {
    mpv_create() -> *mut mpv::mpv_handle;
    mpv_initialize(*mut mpv::mpv_handle) -> i32;
    mpv_terminate_destroy(*mut mpv::mpv_handle);
    mpv_set_option_string(*mut mpv::mpv_handle, *const c_char, *const c_char) -> i32;
    mpv_set_property_string(*mut mpv::mpv_handle, *const c_char, *const c_char) -> i32;
    mpv_get_property(*mut mpv::mpv_handle, *const c_char, mpv::mpv_format, *mut c_void) -> i32;
    mpv_command(*mut mpv::mpv_handle, *mut *const c_char) -> i32;
    mpv_wait_event(*mut mpv::mpv_handle, f64) -> *mut mpv::mpv_event;
    mpv_render_context_create(
        *mut *mut mpv::mpv_render_context, *mut mpv::mpv_handle, *mut mpv::mpv_render_param
    ) -> i32;
    mpv_render_context_update(*mut mpv::mpv_render_context) -> u64;
    mpv_render_context_render(*mut mpv::mpv_render_context, *mut mpv::mpv_render_param) -> i32;
    mpv_render_context_free(*mut mpv::mpv_render_context);
}

#[cfg(target_os = "linux")]
struct Library(NonNull<c_void>);

#[cfg(target_os = "linux")]
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> i32;
}

#[cfg(target_os = "linux")]
impl Library {
    fn open() -> Result<Self, PlaybackError> {
        const RTLD_NOW: i32 = 2;
        // SAFETY: The filename is a NUL-terminated system library soname.
        NonNull::new(unsafe { dlopen(c"libmpv.so.2".as_ptr(), RTLD_NOW) })
            .map(Self)
            .ok_or(PlaybackError::LibraryUnavailable)
    }

    fn symbol(&self, name: &CStr) -> Result<NonNull<c_void>, PlaybackError> {
        // SAFETY: The library is open and the symbol name is NUL-terminated.
        NonNull::new(unsafe { dlsym(self.0.as_ptr(), name.as_ptr()) })
            .ok_or(PlaybackError::LibraryUnavailable)
    }
}

#[cfg(target_os = "linux")]
impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: The owned handle stays open until all libmpv objects are destroyed.
        unsafe { dlclose(self.0.as_ptr()) };
    }
}

pub(super) fn play_video(
    path: &Path,
    controls: watch::Receiver<VideoControls>,
    updates: watch::Sender<VideoUpdate>,
) -> Result<(), PlaybackError> {
    play(path, controls, updates, None)
}

fn play(
    path: &Path,
    mut controls: watch::Receiver<VideoControls>,
    updates: watch::Sender<VideoUpdate>,
    audio_output: Option<&CStr>,
) -> Result<(), PlaybackError> {
    if !path.is_absolute() {
        return Err(PlaybackError::InvalidPath);
    }
    if controls.has_changed().is_err() {
        return Ok(());
    }
    let api = Api::load()?;
    let player = Player::new(&api, audio_output)?;
    if controls.has_changed().is_err() {
        return Ok(());
    }
    let path = CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| PlaybackError::InvalidPath)?;
    player.command(&[c"loadfile", &path])?;
    let started = Instant::now();
    let mut frame = FrameBuffer::default();
    let mut timeline = VideoTimeline::default();
    let mut updated = started;
    let mut playing_frame = false;
    let mut seek = None;

    while let Ok(changed) = controls.has_changed() {
        if player.read_events(&mut frame)? {
            return Ok(());
        }
        if changed {
            let desired = *controls.borrow_and_update();
            if let Some((sequence, position_ms)) = desired.seek
                && Some(sequence) != seek
            {
                let seconds =
                    CString::new(format!("{}.{:03}", position_ms / 1000, position_ms % 1000))
                        .map_err(|_| PlaybackError::Failed)?;
                player.command(&[c"seek", &seconds, c"absolute+exact"])?;
                seek = Some(sequence);
            } else if !desired.paused && timeline.ended {
                player.command(&[c"seek", c"0", c"absolute+exact"])?;
            }
            player.set_paused(desired.paused)?;
        }
        // SAFETY: The renderer remains valid and all render calls use this worker thread.
        if unsafe { (api.mpv_render_context_update)(player.render.as_ptr()) }
            & u64::from(mpv::mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME)
            != 0
            && frame.width > 0
        {
            let pixels = frame.render(&player)?;
            updates.send_modify(|update| {
                update.frame = Some(pixels);
                update.frame_number = update.frame_number.wrapping_add(1);
            });
            playing_frame = true;
        }
        if !playing_frame && started.elapsed() >= START_TIMEOUT {
            return Err(PlaybackError::Failed);
        }
        if changed || updated.elapsed() >= TIMELINE_INTERVAL {
            let current = player.timeline();
            if current != timeline {
                timeline = current;
                updates.send_modify(|update| update.timeline = current);
            }
            updated = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(
            if timeline.paused || timeline.ended {
                30
            } else {
                8
            },
        ));
    }
    Ok(())
}

struct Client<'a> {
    handle: NonNull<mpv::mpv_handle>,
    api: &'a Api,
}

impl Drop for Client<'_> {
    fn drop(&mut self) {
        // SAFETY: This worker owns the handle and has already freed its render context.
        unsafe { (self.api.mpv_terminate_destroy)(self.handle.as_ptr()) };
    }
}

struct Player<'a> {
    client: Client<'a>,
    render: NonNull<mpv::mpv_render_context>,
}

impl<'a> Player<'a> {
    fn new(api: &'a Api, audio_output: Option<&CStr>) -> Result<Self, PlaybackError> {
        // SAFETY: A non-null handle returned here is owned solely by Client.
        let client = Client {
            handle: NonNull::new(unsafe { (api.mpv_create)() }).ok_or(PlaybackError::Failed)?,
            api,
        };
        let handle = client.handle.as_ptr();
        let mut options = [
            (c"config", c"no"),
            (c"load-scripts", c"no"),
            (c"ytdl", c"no"),
            (c"access-references", c"no"),
            (c"audio-file-auto", c"no"),
            (c"sub-auto", c"no"),
            (c"sid", c"no"),
            (c"osd-level", c"0"),
            (c"vo", c"libmpv"),
            (c"force-window", c"no"),
            (c"keep-open", c"yes"),
            (c"cache", c"no"),
            (c"demuxer-max-bytes", c"12MiB"),
            (c"demuxer-max-back-bytes", c"4MiB"),
            (c"vd-lavc-threads", c"2"),
        ]
        .into_iter()
        .chain(audio_output.map(|value| (c"ao", value)));
        options.try_for_each(|(option, value)| {
            // SAFETY: The handle and both NUL-terminated strings live through the call.
            check(unsafe { (api.mpv_set_option_string)(handle, option.as_ptr(), value.as_ptr()) })
        })?;
        // SAFETY: No operation has initialized this valid handle yet.
        check(unsafe { (api.mpv_initialize)(handle) })?;
        let mut params = [
            render_param(API_TYPE, c"sw".as_ptr().cast_mut().cast()),
            render_param(END_PARAMS, ptr::null_mut()),
        ];
        let mut render = ptr::null_mut();
        // SAFETY: The parameter list is terminated and the output pointer is writable.
        check(unsafe {
            (api.mpv_render_context_create)(&mut render, handle, params.as_mut_ptr())
        })?;
        Ok(Self {
            client,
            render: NonNull::new(render).ok_or(PlaybackError::Failed)?,
        })
    }

    fn command(&self, args: &[&CStr]) -> Result<(), PlaybackError> {
        let mut args: Vec<_> = args
            .iter()
            .map(|arg| arg.as_ptr())
            .chain([ptr::null()])
            .collect();
        // SAFETY: The pointer array and strings remain valid and the array ends in NULL.
        check(unsafe {
            (self.client.api.mpv_command)(self.client.handle.as_ptr(), args.as_mut_ptr())
        })
    }

    fn set_paused(&self, paused: bool) -> Result<(), PlaybackError> {
        let value = if paused { c"yes" } else { c"no" };
        // SAFETY: The handle and both NUL-terminated strings are valid.
        check(unsafe {
            (self.client.api.mpv_set_property_string)(
                self.client.handle.as_ptr(),
                c"pause".as_ptr(),
                value.as_ptr(),
            )
        })
    }

    fn property<T>(&self, name: &CStr, format: mpv::mpv_format, value: &mut T) -> bool {
        // SAFETY: Callers supply a matching output type for the requested mpv format.
        unsafe {
            (self.client.api.mpv_get_property)(
                self.client.handle.as_ptr(),
                name.as_ptr(),
                format,
                ptr::from_mut(value).cast(),
            ) >= 0
        }
    }

    fn number(&self, name: &CStr) -> f64 {
        let mut value = 0.0_f64;
        self.property(name, mpv::mpv_format_MPV_FORMAT_DOUBLE, &mut value);
        value
    }

    fn flag(&self, name: &CStr) -> bool {
        let mut value = 0_i32;
        self.property(name, mpv::mpv_format_MPV_FORMAT_FLAG, &mut value) && value != 0
    }

    fn timeline(&self) -> VideoTimeline {
        VideoTimeline {
            position_ms: (self.number(c"time-pos") * 1000.0) as u64,
            duration_ms: (self.number(c"duration") * 1000.0) as u64,
            paused: self.flag(c"pause"),
            ended: self.flag(c"eof-reached"),
        }
    }

    fn read_events(&self, buffer: &mut FrameBuffer) -> Result<bool, PlaybackError> {
        loop {
            // SAFETY: mpv owns this event and its data until the next wait_event call.
            let event =
                unsafe { &*(self.client.api.mpv_wait_event)(self.client.handle.as_ptr(), 0.0) };
            match event.event_id {
                NO_EVENT => return Ok(false),
                SHUTDOWN => return Ok(true),
                END_FILE => {
                    // SAFETY: END_FILE carries an mpv_event_end_file structure.
                    let file = unsafe { event.data.cast::<mpv::mpv_event_end_file>().as_ref() }
                        .ok_or(PlaybackError::Failed)?;
                    return match file.reason {
                        mpv::mpv_end_file_reason_MPV_END_FILE_REASON_EOF
                        | mpv::mpv_end_file_reason_MPV_END_FILE_REASON_STOP
                        | mpv::mpv_end_file_reason_MPV_END_FILE_REASON_QUIT => Ok(true),
                        _ => Err(PlaybackError::Failed),
                    };
                }
                VIDEO_RECONFIG => {
                    buffer.resize(
                        self.number(c"dwidth") as u32,
                        self.number(c"dheight") as u32,
                    );
                }
                _ => {}
            }
        }
    }
}

impl Drop for Player<'_> {
    fn drop(&mut self) {
        // SAFETY: The same worker owns the context and frees it before the client.
        unsafe { (self.client.api.mpv_render_context_free)(self.render.as_ptr()) };
    }
}

#[derive(Default)]
struct FrameBuffer {
    width: u32,
    height: u32,
    stride: usize,
    pixels: Vec<u32>,
}

impl FrameBuffer {
    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        let edge = u64::from(width.max(height));
        let scale =
            |size: u32| ((u64::from(size) * edge.min(u64::from(MAX_EDGE)) / edge) as u32).max(1);
        self.width = scale(width);
        self.height = scale(height);
        self.stride = (self.width as usize).next_multiple_of(16);
        self.pixels.resize(self.stride * self.height as usize, 0);
    }

    fn render(&mut self, player: &Player<'_>) -> Result<MediaPixels, PlaybackError> {
        let mut size = [self.width as i32, self.height as i32];
        let mut stride = self.stride * size_of::<u32>();
        let mut params = [
            render_param(SW_SIZE, size.as_mut_ptr().cast()),
            render_param(SW_FORMAT, c"rgb0".as_ptr().cast_mut().cast()),
            render_param(SW_STRIDE, ptr::from_mut(&mut stride).cast()),
            render_param(SW_POINTER, self.pixels.as_mut_ptr().cast()),
            render_param(END_PARAMS, ptr::null_mut()),
        ];
        // SAFETY: The buffer is four-byte aligned and covers stride times height bytes.
        // All parameters remain valid for this call and the array is terminated.
        check(unsafe {
            (player.client.api.mpv_render_context_render)(
                player.render.as_ptr(),
                params.as_mut_ptr(),
            )
        })?;
        let mut rgba = Vec::with_capacity(self.width as usize * self.height as usize * 4);
        for row in self.pixels.chunks_exact(self.stride) {
            for pixel in &row[..self.width as usize] {
                let [r, g, b, _] = pixel.to_ne_bytes();
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }
        Ok(MediaPixels {
            width: self.width,
            height: self.height,
            rgba: Arc::new(rgba),
        })
    }
}

fn render_param(r#type: mpv::mpv_render_param_type, data: *mut c_void) -> mpv::mpv_render_param {
    mpv::mpv_render_param {
        type_: r#type,
        data,
    }
}

fn check(result: i32) -> Result<(), PlaybackError> {
    if result < 0 {
        Err(PlaybackError::Api(result))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{process::Command, thread};

    #[test]
    #[ignore = "requires system ffmpeg to generate an audio/video fixture"]
    fn video_renders_pauses_seeks_and_replays_without_a_window() {
        let path = std::env::temp_dir().join(format!("tg-video-{}.mp4", std::process::id()));
        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-v",
                "error",
                "-nostdin",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=800x450:rate=24:duration=3",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=3",
                "-c:v",
                "mpeg4",
                "-threads",
                "1",
                "-c:a",
                "aac",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());

        thread::scope(|scope| {
            let (desired, controls) = watch::channel(VideoControls::default());
            let (updates, frame) = watch::channel(VideoUpdate::default());
            let started = Instant::now();
            let player = scope.spawn(|| play(&path, controls, updates, Some(c"null")));
            let first = wait_for(&frame, |update| update.frame_number >= 2);
            let image = first.frame.unwrap();
            assert_eq!((image.width, image.height), (640, 360));
            assert!(
                image
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|pixel| pixel[0] > 100 && pixel[3] == 255)
            );
            eprintln!("Two frames in {:?}", started.elapsed());

            desired.send_modify(|control| control.paused = true);
            wait_for(&frame, |update| update.timeline.paused);
            desired.send_modify(|control| control.seek = Some((0, 1800)));
            wait_for(&frame, |update| {
                update.timeline.position_ms.abs_diff(1800) < 100
            });

            desired.send_modify(|control| control.paused = false);
            wait_for(&frame, |update| update.timeline.ended);
            desired.send_modify(|control| control.paused = false);
            wait_for(&frame, |update| {
                !update.timeline.ended && update.timeline.position_ms < 1000
            });
            drop(desired);
            assert_eq!(player.join().unwrap(), Ok(()));
        });

        thread::scope(|scope| {
            let (desired, controls) = watch::channel(VideoControls::default());
            let (updates, frame) = watch::channel(VideoUpdate::default());
            let player = scope.spawn(|| play(&path, controls, updates, Some(c"null")));
            wait_for(&frame, |update| update.frame.is_some());
            drop(desired);
            assert_eq!(player.join().unwrap(), Ok(()));
        });

        std::fs::remove_file(path).unwrap();
    }

    fn wait_for(
        frame: &watch::Receiver<VideoUpdate>,
        ready: impl Fn(&VideoUpdate) -> bool,
    ) -> VideoUpdate {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(5) {
            let update = frame.borrow().clone();
            if ready(&update) {
                return update;
            }
            assert!(frame.has_changed().is_ok(), "video worker quit prematurely");
            thread::sleep(Duration::from_millis(15));
        }
        panic!("timed out waiting for video: {:?}", frame.borrow());
    }
}
