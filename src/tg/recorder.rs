//! Linux microphone capture using a private, bounded Ogg Opus file.

#[cfg(target_os = "linux")]
use std::time::Duration;

use iced::futures::channel::mpsc;
use tokio::sync::watch;

use crate::domain::{VoiceCapture, VoiceClip};

#[cfg(target_os = "linux")]
pub(super) fn capture(
    control: watch::Receiver<bool>,
    mut events: mpsc::Sender<VoiceCapture>,
) -> Result<VoiceClip, &'static str> {
    use std::{
        io::Write,
        process::{Command, Stdio},
        thread,
        time::Instant,
    };

    let path = crate::domain::LocalAttachment::stage_voice()
        .map_err(|_| "Couldn't create a private recording file.")?;
    let executable = super::adapter::executable_on_path("ffmpeg")
        .ok_or("Install ffmpeg with PulseAudio and Opus support to record voice messages.")?;
    let mut child = Command::new(executable)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "pulse",
            "-i",
            "default",
            "-ac",
            "1",
            "-ar",
            "48000",
            "-c:a",
            "libopus",
            "-application",
            "voip",
            "-b:a",
            "24k",
            "-t",
            "1200",
            "-fs",
            "8388608",
            "-f",
            "ogg",
        ])
        .arg(path.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Couldn't start the microphone recorder.")?;
    let started = Instant::now();
    let mut seconds = 0;
    let mut finish_by = None;
    loop {
        if control.has_changed().is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Recording cancelled.");
        }
        if *control.borrow() && finish_by.is_none() {
            if let Some(mut input) = child.stdin.take() {
                let _ = input.write_all(b"q\n");
            }
            finish_by = Some(Instant::now() + Duration::from_secs(2));
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err("Couldn't record. Check the microphone and audio service."),
            Ok(None) if finish_by.is_none_or(|deadline| Instant::now() < deadline) => {}
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Couldn't finish the recording.");
            }
        }
        let elapsed = started.elapsed().as_secs() as u32;
        if elapsed != seconds && finish_by.is_none() {
            seconds = elapsed;
            let _ = events.try_send(VoiceCapture::Elapsed(seconds));
        }
        thread::sleep(Duration::from_millis(60));
    }
    let milliseconds = opus_milliseconds(path.path()).ok_or("The recording contains no audio.")?;
    if milliseconds < 250 {
        return Err("Record at least a quarter of a second.");
    }
    Ok(VoiceClip {
        file: path,
        seconds: milliseconds.div_ceil(1000) as u32,
    })
}

#[cfg(not(target_os = "linux"))]
pub(super) fn capture(
    _: watch::Receiver<bool>,
    _: mpsc::Sender<VoiceCapture>,
) -> Result<VoiceClip, &'static str> {
    Err("Microphone recording is available on Linux.")
}

#[cfg(target_os = "linux")]
fn opus_milliseconds(path: &str) -> Option<u64> {
    use std::{
        fs::File,
        io::{Read, Seek, SeekFrom},
    };
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    if length > 8 * 1024 * 1024 + 65536 {
        return None;
    }
    let mut header = [0; 27];
    let mut lacing = [0; 255];
    let mut preskip = None;
    while file.read_exact(&mut header).is_ok() {
        if &header[..4] != b"OggS" {
            return None;
        }
        let lacing = &mut lacing[..usize::from(header[26])];
        file.read_exact(lacing).ok()?;
        let payload: usize = lacing.iter().map(|size| usize::from(*size)).sum();
        if preskip.is_none() {
            let mut opus = [0; 19];
            if payload < opus.len() {
                return None;
            }
            file.read_exact(&mut opus).ok()?;
            if &opus[..8] != b"OpusHead" || opus[9] != 1 {
                return None;
            }
            preskip = Some(u64::from(u16::from_le_bytes([opus[10], opus[11]])));
            file.seek(SeekFrom::Current((payload - opus.len()) as i64))
                .ok()?;
        } else {
            file.seek(SeekFrom::Current(payload as i64)).ok()?;
        }
        if header[5] & 4 != 0 && file.stream_position().ok()? <= length {
            let granule = u64::from_le_bytes(header[6..14].try_into().ok()?);
            return Some(granule.checked_sub(preskip?)? / 48);
        }
    }
    None
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a PulseAudio source, ffmpeg, and libopus"]
    fn captures_and_stops_a_pulse_source() {
        let (control, receiver) = watch::channel(false);
        let (events, _received) = mpsc::channel(4);
        let worker = std::thread::spawn(move || capture(receiver, events));
        std::thread::sleep(Duration::from_millis(1600));
        control.send(true).unwrap();
        let clip = worker.join().unwrap().unwrap();
        assert!((1..=3).contains(&clip.seconds));

        let (control, receiver) = watch::channel(false);
        let (events, _received) = mpsc::channel(4);
        let worker = std::thread::spawn(move || capture(receiver, events));
        std::thread::sleep(Duration::from_millis(500));
        drop(control);
        assert_eq!(worker.join().unwrap().unwrap_err(), "Recording cancelled.");
        crate::domain::flush_clipboard_cleanup();
    }

    #[test]
    #[ignore = "requires ffmpeg with libopus"]
    fn measures_a_mono_ogg_opus_clip() {
        let file = crate::domain::LocalAttachment::stage_voice().unwrap();
        assert!(
            std::process::Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=duration=1.2",
                    "-ac",
                    "1",
                    "-c:a",
                    "libopus",
                    "-f",
                    "ogg"
                ])
                .arg(file.path())
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(opus_milliseconds(file.path()), Some(1200));
    }
}
