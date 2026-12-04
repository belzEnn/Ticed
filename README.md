# Ticed

An unofficial, early-stage Telegram desktop client written in Rust. The goals
are low memory use and a fast, responsive interface, with a small, focused
feature set rather than parity with Telegram Desktop.

> **Status:** pre-alpha. Nothing is released yet. See [ROADMAP.md](ROADMAP.md)
> for the plan and [docs/spec.md](docs/spec.md) for the specification.

## Goals

- Low RSS and quick startup (measured and tracked in `docs/perf.md`)
- Native UI with iced, no browser engine or web view
- A clean boundary between the Telegram backend and the interface

## Disclaimer

Ticed is an independent project. It is not affiliated with, endorsed by, or
sponsored by Telegram. You need your own API credentials from
https://my.telegram.org. Please follow the Telegram API Terms of Service; the
use of third-party clients can lead to limits on an account, so test with a
secondary account or the Telegram test servers.
On Linux, desktop notifications use `notify-send` and the session's
notification service. Notifications show the chat title and a generic
message indicator.

On Linux, web links in messages open in the default browser via `xdg-open`.
Telegram links to chats and messages open in the client.

On Linux, install `zenity` to attach local files. Use the paperclip in the
composer to choose up to eight files.
You can also press **Ctrl+V** in the composer after copying files in a file
manager or taking a screenshot that copies a PNG to the clipboard. A PNG of
up to 16 MiB appears as `clipboard.png`. Supported images open a preview with
a caption and a **Send as a document** option. Images are sent as photos by
default when the chat allows it. The caption goes with the first attachment.
Attachment paste uses `wl-paste` from `wl-clipboard` on Wayland or `xclip` on
X11, with the system `timeout` command. Text paste works with or without these
tools.

Video playback uses the system `libmpv` library. Install its development
package to build the app. Videos open in the same viewer as photos, with
pause and seek controls.

Install `mpv` and make it available on `PATH` for voice messages. Select
**Play** to listen in the conversation. Click the message again to stop
playback or cancel the download.

The emoji picker displays a subset of Google's Noto 3D emoji PNGs
from revision [e20cbc2](https://github.com/googlefonts/noto-emoji/tree/e20cbc2/3D/png/72),
resampled to 36 px and stored as RGBA. See the
[upstream notice](src/ui/components/noto-3d-emoji.LICENSE).

On Linux, recording a voice message requires `ffmpeg` with PulseAudio input
and the `libopus` encoder. The microphone uses the default input of
PulseAudio or PipeWire's PulseAudio service. Preview playback uses `mpv`.
