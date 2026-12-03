# UI visual baseline

The fixture renders the production view with iced 0.14 and tiny-skia using an
in-memory adapter. The original five dialogs and nine messages are fixed for
comparisons with earlier releases. A second fixture adds Cyrillic, Ukrainian, Arabic, Japanese,
combining marks, a Unicode emoji sequence, dates, unread messages, a spoiler,
two synthetic portrait photos, and a document with transfer and error states.

| Setting | Baseline |
| --- | --- |
| Content viewport | 680 × 480, 1024 × 768, 1440 × 900, and 1920 × 1024 logical px |
| Scale | 100%, with separate 150% media and picker captures at 680 × 480 |
| Theme | Light and dark |
| Font | iced default sans-serif and the system font configuration |
| History position | At the latest message |
| Timestamp clock | UTC |
| Pointer | Outside the view |

## Capture the fixture

Build with the project's usual local TDLib installation. Run this command in the
repository root.

```sh
UI_BASELINE_DIR=/tmp/tg-desktop-rs-baseline \
  cargo +stable test --release --locked ui::visual::capture_visual_baseline -- --ignored --exact
```

The test writes PPMs for both themes. The names `default`, `minimum`, and
`wide` match the original fixture. The `media-*`, `document-*`, and `emoji-*`
frames show the extended fixture. The emoji captures hold the animation at
its resting appearance. The 150% minimum window produces a 1020 × 720 raster.
ImageMagick can convert the PPMs to PNG.

```sh
for shot in /tmp/tg-desktop-rs-baseline/*.ppm; do
  magick "$shot" "${shot%.ppm}.png"
done
```

For a subsequent change, use separate output directories and the same toolchain,
fonts, and renderer. Compare each matching screenshot visually or generate a
difference image with `magick compare before.ppm after.ppm diff.png`. The regular
test suite checks that the sidebar, header, history, and composer fit at the
minimum, default, and 1920 × 1024 window sizes. Screenshot generation is opt-in.
Pixel comparisons have no automated pass or fail threshold.

## Compare with Telegram Desktop

Use a test account with synthetic conversations in Telegram Desktop. Capture
the same messages at 100% scale in its light and dark themes. Match the content
viewport dimensions and latest-message position, and crop window decorations.
Record the Telegram Desktop version, OS, font configuration, and theme with the
captures. Compare panel proportions, spacing, text hierarchy, dialogue states,
bubble alignment, and the composer side by side. Qt text rendering, system font
fallback, native decorations, and wallpaper affect the raster result. This
phase used the following sources as references for those layout and style roles.

- [Window and column geometry](https://github.com/telegramdesktop/tdesktop/blob/dev/Telegram/SourceFiles/window/window.style)
- [Dialog metrics and styles](https://github.com/telegramdesktop/tdesktop/blob/dev/Telegram/SourceFiles/dialogs/dialogs.style)
- [Dialog row states](https://github.com/telegramdesktop/tdesktop/blob/dev/Telegram/SourceFiles/dialogs/ui/dialogs_layout.style)
- [History header and composer geometry](https://github.com/telegramdesktop/tdesktop/blob/dev/Telegram/SourceFiles/history/history_widget.cpp)
- [Message layout and content](https://github.com/telegramdesktop/tdesktop/blob/dev/Telegram/SourceFiles/history/view/history_view_message.cpp)
- [Embedded Day and Night themes](https://github.com/telegramdesktop/tdesktop/blob/dev/Telegram/SourceFiles/window/themes/window_themes_embedded.cpp)

The UI uses the Telegram Desktop Classic and Tinted base colors with
independent caps on the conversation lane and bubbles. The comparison includes the original
fixture and a second matched pair with two portrait photos and a document.
The native replay covers search, the message menu, a multiline reply,
photo viewing, document progress and cancellation, and the popup and dock.
Test DC remains necessary for live Telegram behavior.

## Palette sources

The base colors come from Telegram Desktop revision
[`1b35e2f`](https://github.com/telegramdesktop/tdesktop/commit/1b35e2f82facfa8a0417921e186f63ea0452e13a).
The light theme uses
[Classic](https://github.com/desktop-app/lib_ui/blob/b635328ff739f38c495601b5fc5e03688210143d/ui/colors.palette).
The dark theme uses
[Tinted](https://github.com/telegramdesktop/tdesktop/blob/1b35e2f82facfa8a0417921e186f63ea0452e13a/Telegram/Resources/night.tdesktop-theme).
The light history backdrop uses the first
[Classic gradient stop](https://github.com/telegramdesktop/tdesktop/blob/1b35e2f82facfa8a0417921e186f63ea0452e13a/Telegram/SourceFiles/data/data_wall_paper.cpp#L695)
as a flat fill. Tinted supplies a solid `#0E1621` wallpaper color.
Secondary labels and focus outlines use colors chosen for their local surfaces.
The original Classic white selected-row text on `#419FD9` has a 2.92:1
contrast ratio. Tinted's white on `#2B5278` measures 8.14:1.

## Native visual fixture

Build the opt-in fixture and launch it on the desktop. It uses the production
view and keeps all chats, media, and search results in the process.

```sh
cargo +stable build --release --locked --features native-perf
TG_PERF_FIXTURE=1 TG_UI_NATIVE_DEMO=1 ./target/release/tg-desktop-rs
```

Add `TG_UI_DEMO_SCALE_150=1` for the 150% pass. The default native performance
fixture remains available with `TG_PERF_FIXTURE=1`. Use the native replay and
Test DC commands in the [performance guide](performance-guide.md).

## Acceptance checks

| Scenario | Result |
| --- | --- |
| Minimum window, multiline draft and resize | Headless bounds at 680 × 480. Native drag moved the sidebar from 224 px to 265 px and double-click restored 224 px. The multiline draft stayed in the editor. |
| Wide dark conversation, photos and document | Matched before/after at 1920 × 1024, including the 352 px automatic sidebar. Native photos, document progress, and cancellation. |
| Search with keyboard | Native Ctrl+K and Ctrl+F, a focused result opened with Tab and Enter, anchored history, and result highlight. |
| Switch chats with request or menu open | Request-ID regression test for A → B → A and headless popup input shielding. |
| Read older messages and return to latest | Native wheel replay and latest affordance. Automated prepend, read-boundary, and row-cache checks. |
| Send, reply, edit, delete, and forward | Native search-to-reply flow with a simulated send acknowledgment and return to the latest message. Edit, delete, and forwarding covered by application tests. |
| Emoji picker and resize | Native popup and dock, Unicode insertion, dock resize, and 150% popup. Headless selection replacement and Escape priority. |
| Network recovery | Application reconnect test covers retry and draft retention. Live recovery requires Test DC. |
| Download and media | Native synthetic photo viewer and transfer progress. With ffmpeg and libmpv, the optional preview decode and video playback tests passed. Real transfers require Test DC. |
| Theme and motion | Both themes captured at 100% and 150%. Reduce motion bypasses the picker entrance, sticky-date fade, and highlight fade. Controls with immediate feedback keep their normal interaction states. |
| Input method and presentation | Native keyboard replay exercised shortcuts and multiline input. Live IME composition and compositor frame pacing require a dedicated input and presentation trace. |

## Extending message rendering

The message component chooses a borrowed text or placeholder view, then applies
the shared bubble, reply and forward details, metadata, and context-menu
interaction. Future photos, GIFs, videos, documents, and stickers can add
content variants when the domain exposes the required data. The history owns
pagination and scroll geometry. It can later build visible rows on demand
using the same row renderer and stable domain IDs. Current rows have variable
height and the history draws all loaded rows that intersect the viewport.
