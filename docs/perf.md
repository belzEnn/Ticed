# Performance measurements

## In-app audio and video playback

On Linux, the app loads libmpv when video playback starts and releases the
player when the viewer closes. The software renderer caps output at 640
pixels on the longest edge. The playback channel holds one decoded frame,
which the renderer replaces as playback advances. Voice notes use an mpv
process with no video output.

Three local runs used generated media and mpv's null audio output. The
video measurement used an 800 × 450 clip at 24 FPS with an AAC track. The
test process reached two decoded frames after a median of 561 ms, with
RSS rising from 5,460 KiB to 91,376 KiB. For a two-second Ogg/Opus voice
note, the headless mpv process reached its audio-start marker after a
median of 106 ms at 71,600 KiB RSS.

According to the synthetic sign-in screen test, median startup RSS was
10,292 KiB before the feature, 56,748 KiB with libmpv linked directly,
and 10,840 KiB after switching to on-demand loading. The corresponding
before and on-demand startup times were 50.9 ms and 49.6 ms. Each variant
was measured three times. The video test measures decoding and rendering
into a memory buffer and excludes drawing the frame in the iced viewer.

Authenticated Test DC measurements after login, after opening a chat, and
after one hour remain pending.

## Voice messages with the external player (historical)

The previous implementation opened an mpv control window for voice notes.
On Linux, it used a software graphics output for that window.

Three runs on the Linux desktop used mpv 0.42.0 and a two-second synthetic
Ogg/Opus recording. Timing runs used mpv's null audio output. Latency is the
time from launching mpv to its audio-start marker. RSS is the player's
process RSS at that marker.

| Player output | Median latency | Median RSS |
| --- | ---: | ---: |
| Automatic video output | 1,002 ms | 345,300 KiB |
| Software video output (Wayland) | 170 ms | 81,732 KiB |
| Software video output (X11) | 143 ms | 84,616 KiB |

## Network recovery (Phase 5.1)

TDLib drives reconnection through connection-state updates. The app uses no
network polling, keeps the loaded history and draft, and retries interrupted
dialog and history reads once when TDLib is online. Sends are never replayed by
this recovery. Simulated coverage includes a timeout reported after reconnection.
Authenticated Test DC RSS and reconnect latency still need a live measurement.

## Clean shutdown (Phase 5.2)

Closing the window stops the supervisor, asks TDLib to flush its databases,
and waits for the matching closed state with a ten-second limit. There is
no new periodic work. A native X11 smoke test sent a window-close request
to an isolated instance before sign-in. TDLib confirmed closure and the
process exited successfully. Authenticated RSS is covered by the release gate.

## Synthetic software-renderer UI

Three release runs of the iced/tiny-skia synthetic chat screen. The screen has
100 scrollable chat rows, 50 text messages in the selected chat, and a composer.
It uses no Telegram connection, real account data, media, or live updates.

| Metric | Median | Raw runs |
| --- | ---: | --- |
| First frame | 76.08 ms | 76.83 / 74.28 / 76.08 ms |
| RSS immediately after process creation (`VmRSS`) | 28 KiB* | 104 / 28 / 24 KiB |
| RSS at UI ready (`VmRSS`) | 23,764 KiB | 23,764 / 23,712 / 23,852 KiB |
| RSS after idle interval (`VmRSS`) | 24,012 KiB | 29,660 / 23,936 / 24,012 KiB |
| CPU during idle interval | 0.00% | 0.30 / 0.00 / 0.00% |

\* The launch RSS sample is taken immediately after spawning the process, before
the executable has finished loading. Its 24–104 KiB values are not a useful
representation of application memory and should not be compared with a running
window. Use the UI-ready and idle RSS values for comparisons.

CPU is computed from process CPU-time ticks over each 10-second idle interval.
The observed zero values mean no CPU tick was recorded in those intervals; they
do not establish a finer-grained 0.00% load. Three runs were performed, with
the median reported above. The raw values are in
[`experiments/results-soft-synthetic.csv`](../experiments/results-soft-synthetic.csv).

### Measurement method

- Release executable built with `cargo +stable build --manifest-path
  experiments/render-soft/Cargo.toml --release`.
- Ran `python3 experiments/measure_all.py --runs 3 --interaction 15 --idle 10`.
- RSS is `VmRSS` from `/proc/<pid>/status`, recorded after process creation,
  when the program reports `UI_READY=chats:100,messages:50`, and after the idle
  interval.
- First-frame time starts at the first instruction in `main` and ends when
  iced delivers its first `window::frames()` event. It is a first-frame event,
  not a compositor presentation timestamp.
- Each run allowed 15 seconds for manual scrolling, followed by 10 seconds
  without interaction for CPU and idle RSS sampling.
- Median: middle value of the three runs. CPU values are per-run averages over
  the idle interval, then medianed.

### Environment

| Item | Value |
| --- | --- |
| Date | 2026-11-11 |
| OS | Arch Linux rolling, x86_64 |
| Kernel | Linux 7.2.14-arch1-1 |
| CPU | AMD Ryzen 5 6600H with Radeon Graphics, 6 cores / 12 threads |
| Memory | 14 GiB visible to the measurement process |
| Rust | `rustc 1.98.0 (88d9e12ae 2026-08-18)` stable |
| iced | `0.14.0` |
| Renderer | `tiny-skia` (`iced_tiny_skia 0.14.1`) |

The experiment verifies a moderately populated UI on the software renderer.
It does not establish performance with real Telegram data or continuous live
updates. Backend measurements and a WGPU comparison are not recorded here.

## Backend adapter (Phase 1.1)

RSS and response-time measurements for an authenticated TDLib session have not
been collected yet. The adapter introduces one TDLib receive thread, one small
Tokio supervisor runtime, and bounded channels (64 queued updates and events;
8 queued commands). Record the required after-login, open-chat, and idle-hour
measurements when the adapter is run against a test account.

## Login flow (Phase 1.2)

The login UI adds three small input strings and one inline-error string to
application state. The password field is masked and its stored value is
cleared after submission and on authorization changes. Authorization errors
are converted to fixed display messages, so TDLib error text is not retained.
No media, message history, or unbounded cache is added by this slice.

RSS measurements after login, opening a chat, and one idle hour remain pending.
Measure these scenarios against the Telegram test server with a test account.

## Session persistence and logout (Phase 1.3)

TDLib's database directory remains under the configured application data
directory, allowing a session to resume after a restart. Logout uses TDLib's
proper `logOut` request, which removes local session data and closes the client;
the application waits for the resulting `Closed` authorization state before it
starts a fresh TDLib client and returns to phone authorization. This adds no
in-memory cache. RSS measurements on an authenticated session remain pending.

## Chat list display (Phase 2.1)

The main chat list retains at most 50 lightweight summaries in application
state. TDLib loads at most 50 chats for the initial display; no avatars or
media are downloaded. RSS measurements after login, opening a chat, and one
idle hour remain pending until the slice is run with a Telegram test account.

## Open chat and history (Phase 3.1)

Opening a chat tells TDLib which chat is active and requests history in bounded
pages until up to 50 messages are available. Application state retains only
the selected chat's messages; switching chats clears the previous history.
RSS measurements after login, opening a 50-message chat, and one idle hour
remain pending until measured with a Telegram test account.

## Load older messages (Phase 3.2)

The open chat begins with at most 50 messages and requests another page of 50
when scrolling reaches approximately the 30th message from newest. Text history
is retained only for the selected chat and cleared when another chat is opened;
there is no separate history cache. Memory use can therefore grow with the
number of pages visited in the active chat. RSS measurements after login,
opening a chat, and one idle hour remain pending with a Telegram test account.

## Phase 6.1 — replies and forwarding

Reply previews reuse open history before querying TDLib. Each preview field
is limited to 100 Unicode characters plus an ellipsis. At most four original
messages are fetched concurrently, and the first history page renders before
these lookups finish. The UI releases saved previews when the chat changes.
The destination picker reuses the bounded main chat list.

RSS after login, after opening a 50-message chat, and after one idle hour
remains pending, along with reply-preview latency and an end-to-end forwarding
check. This environment could not start the GUI on Wayland or bind an Xvfb
display, so no authenticated Telegram test-DC session was exercised.

## Phase 6.2 — edit and delete messages

Opening an outgoing message's menu requests its properties once. It adds no
per-message permission cache or history fetch. Mutations run off the backend
command loop, with one mutation tracked by the UI at a time. Editing holds
one existing draft while reusing the composer. Live changes update the loaded
rows and related previews in place.

RSS after login, after opening a 50-message chat, and after one idle hour
remains pending, along with edit and delete latency and an end-to-end check
against Telegram's test DC.

## Phase 6.3 — mark messages as read

The visible history uses existing layout bounds and a binary search to find
the bottommost eligible row. It allocates no per-message visibility cache.
Read boundaries are coalesced into one request at a time. Inbox updates
apply the count directly without querying the chat again. Outgoing checks
use one boundary per listed private chat. TDLib provides the account user
ID at sign-in so Saved Messages can be excluded.

RSS after login, after opening a 50-message chat, and after one idle hour
remains pending, along with the delay from viewing a message to the unread
count changing on Telegram's test DC.

## Phase 6.4 — text entities

Each formatted row stores byte boundaries and combined style flags beside
its existing text. Plain rows allocate no formatting runs and use the plain
text widget. Styled fragments borrow the original text. UTF-16 conversion
and span sorting run when TDLib content arrives. The conversion table is
temporary. Spoiler reveal state lives on the loaded message row. The UI
builds masked fragments only for concealed spoilers.

RSS after login, after opening a 50-message chat, and after one idle hour
remains pending, along with rendering and live edit verification on
Telegram's test DC.

## Phase 6.5 — UI Foundation

Five paired synthetic runs compared the production views at `97d68fe` and
Phase 6.5, with 50 dialogs and 50 text messages, a 1024 × 768 viewport, and
the tiny-skia renderer. Each run used a fresh debug test process on the same
machine. After one warm-up, the probe rebuilt the view and recorded draw
primitives 50 times using the same widget tree. It then rasterized one
frame and read Linux `VmRSS`.

| Metric | Before | Phase 6.5 |
| --- | ---: | ---: |
| Median layout and draw preparation per iteration | 0.652 ms | 0.773 ms |
| Median process RSS after one rasterized frame | 18,692 KiB | 18,928 KiB |
| Per-run preparation averages (ms) | 0.652 / 0.660 / 0.650 / 0.641 / 0.655 | 0.770 / 0.795 / 0.773 / 0.781 / 0.768 |
| Per-run RSS (KiB) | 18,784 / 18,692 / 18,664 / 18,676 / 18,916 | 19,176 / 18,888 / 18,928 / 18,768 / 19,224 |

The new view added 0.121 ms and 236 KiB to these medians. These debug,
offscreen measurements exclude GPU or compositor presentation, the Telegram
worker, idle behavior, and interactive input. The earlier release window
probe measured a different workload.

The message rows borrow the open history and introduce no media buffers or
row cache. They build rows for the loaded history and use widget layout
bounds for read tracking. The UI adds no recurring subscription. A display
connection and an authenticated test session were unavailable. RSS after
login, opening a 50-message chat, and one idle hour, plus scroll and resize
latency, remain pending.

### Phase 6.5 — compact layout follow-up

Seven paired runs on the same headless debug workload compared the prior
Phase 6.5 baseline (`2d9fbf1`) with the compact layout. The new dialog rows
display last-message metadata. The layout can also show more messages in
the same viewport.

| Metric | Before | Compact layout |
| --- | ---: | ---: |
| Median view, layout, and draw preparation per iteration | 0.762 ms | 0.813 ms |
| Median RSS after one rasterized frame | 19,004 KiB | 19,236 KiB |

The deltas were 0.051 ms and 232 KiB. These measurements cover a 1024 × 768
viewport and fixed synthetic data. Native scrolling and resizing latency
and the authenticated RSS scenarios remain pending.

## Phase 7.1 — virtualized history

Five paired headless debug runs compared `b05a9e6` with Phase 7.1 using 50
dialog summaries and a 1024 × 768 viewport. The tiny-skia probe warmed up
for five iterations, measured 50 view, layout, and draw preparation
iterations, then rasterized one frame and sampled Linux `VmRSS`.

| Loaded messages | Preparation before | Preparation after | RSS before | RSS after |
| ---: | ---: | ---: | ---: | ---: |
| 50 | 0.788 ms | 0.669 ms | 22,256 KiB | 21,404 KiB |
| 250 | 1.605 ms | 0.692 ms | 26,696 KiB | 21,460 KiB |

The medians at 250 messages fell by 57% for preparation and 20% for RSS.
The history stores at most 1,024 measured heights and a position per loaded
message. The probe covers a warm viewport and excludes TDLib, native input
latency, and presentation. Reproduce it with
`UI_PERF_MESSAGES=250 cargo test measure_scrolling_at_scale -- --ignored --nocapture`.

Authenticated test-DC RSS remains pending after login, after opening a chat,
and after one hour of operation.

## Phase 7.2 — upward history prefetch

Five paired headless debug runs compared `128ba79` with Phase 7.2 using the
same 1024 × 768 tiny-skia probe and 50 dialog summaries.

| Loaded messages | Preparation before | Preparation after | RSS before | RSS after |
| ---: | ---: | ---: | ---: | ---: |
| 50 | 0.666 ms | 0.665 ms | 21,488 KiB | 21,420 KiB |
| 250 | 0.700 ms | 0.695 ms | 21,412 KiB | 21,496 KiB |

These medians cover view, layout, and draw preparation with a warm viewport.
Older-page requests run alongside the update loop, with one pending request
for the active chat and up to 50 messages per page. Request latency and
authenticated RSS after login, opening a chat, and one hour of operation
remain pending on Telegram's test DC.

## Phase 7.3 — lazy dialog pages

Five paired headless debug runs compared `d77b1f1` with Phase 7.3 using the
1024 × 768 tiny-skia probe with 50 dialog summaries in both builds.

| Loaded messages | Preparation before | Preparation after | RSS before | RSS after |
| ---: | ---: | ---: | ---: | ---: |
| 50 | 0.660 ms | 0.661 ms | 21,524 KiB | 21,476 KiB |
| 250 | 0.694 ms | 0.703 ms | 21,560 KiB | 21,424 KiB |

These medians cover view, layout, and draw preparation with a warm viewport.
At sign-in the application requests up to 50 dialog summaries. Later requests
read the ranked IDs from TDLib and resolve only the requested range. Network
page latency and authenticated RSS after login, opening a chat, and one hour
of operation remain pending on Telegram's test DC.

## Phase 7.4 — bounded caches

Five paired headless debug runs compared `abbfe13` with Phase 7.4 using
the 1024 × 768 tiny-skia probe and 50 dialog summaries.

| Loaded messages | Preparation before | Preparation after | RSS before | RSS after |
| ---: | ---: | ---: | ---: | ---: |
| 50 | 0.659 ms | 0.657 ms | 21,544 KiB | 21,708 KiB |
| 250 | 0.691 ms | 0.691 ms | 21,608 KiB | 21,732 KiB |

These medians cover a fixed, warm viewport. Cache tests separately verify
that scrolling in either direction retains at most 150 dialog summaries
and 250 history rows, with separate storage for active actions.

Run `scripts/check-rss.sh PID MAX_GROWTH_KIB` once the client is signed in
to sample RSS every minute for an hour. The script reports the largest
increase over the first sample and exits with status 1 if it exceeds the
limit. A short smoke test passed for a stable process and detected more
than 32 MiB of growth in a process that allocated a 32 MiB buffer.

Authenticated test-DC RSS after login, after opening a chat, and after one
hour of operation remains pending.

## Phase 7.5 — Performance Optimization I

Targets are idle CPU near zero, 60 Hz presentation with frame intervals at
or below 16.7 ms, input and chat switching below 100 ms, and RSS substantially
below Telegram Desktop on the same account. History and dialog caches must
remain bounded during long sessions.

### Environment and workloads

- Arch Linux x86-64, Linux 7.2.15-arch1-1, AMD Ryzen 5 6600H with Radeon
  Graphics, 6 cores / 12 threads, approximately 14.8 GiB of RAM.
- Rust stable 1.98.0, iced 0.14.0, iced_tiny_skia 0.14.1, tiny-skia
  0.11.4, cosmic-text 0.15.0, and TDLib 1.8.61. Both variants used
  Cargo's release profile with the pinned dependencies.
- Headless software rasterization, 1024 × 768 logical pixels at 1× scale.
  The resize test varies width from 900 to 1026 pixels. Fontconfig matched
  Noto Sans for sans-serif and reported no Japanese-capable font.
- Baseline `920345c` and the optimized build use the same probe, invoked as
  `UI_PERF_SCENARIO=scroll UI_PERF_MESSAGES=250 cargo +stable test --release --locked measure_interactive_ui -- --ignored --nocapture`.
  See the [measurement guide](performance-guide.md) for the other commands,
  the Latin-only control, and how to prepare the baseline.
- 50 dialogs in each simulated workspace fixture. Each interactive
  result contains 50 timed iterations after five warmup iterations.
  The scroll scenario moves upward by 70 pixels and periodically returns
  to the end. It intentionally builds the root each iteration and counts
  further layouts requested by widget events. The 1,000- and
  10,000-message fixtures bypass production history eviction. No accounts,
  server requests, or compositor presentation are involved.
- The stress fixture mixes ordinary rows, replies and rich text, including
  a long Latin/Greek/Japanese line repeated in every eleventh message.
  The Latin-only control replaces those scripts with Latin text of
  comparable length. Typing starts after a draft with 100 lines has been
  pasted. The older-page variant injects a synthetic page midway through
  the same typing sequence. Switching uses fresh 50-message pages delivered
  through simulated backend events.
- Startup times one login-screen layout and screenshot from application
  boot in a test process. CPU time is process user plus system ticks
  with `CLK_TCK=100`, including warmup. Linux RSS and peak RSS are
  `VmRSS` and `VmHWM` sampled at the end of each run.

### Synthetic timings

Total includes event handling, root view and diff, workspace construction
within layout, draw preparation, and full-frame screenshot rasterization
with readback. Times are p50 / p95 in milliseconds. Startup is a single
sample. Each row shows one run of each binary.

| Scenario | Total before | Total after | Layout before | Layout after |
| --- | ---: | ---: | ---: | ---: |
| Startup, login screen | 8.055 / 8.055 | 6.987 / 6.987 | 0.343 / 0.343 | 0.340 / 0.340 |
| Scroll, 100 messages | 224.047 / 449.939 | 10.413 / 246.812 | 215.622 / 439.642 | 0.524 / 237.160 |
| Scroll, 250 messages | 231.285 / 467.163 | 10.146 / 241.733 | 223.716 / 458.019 | 0.519 / 230.807 |
| Scroll, 1,000 messages | 232.384 / 252.263 | 8.907 / 10.550 | 224.685 / 244.062 | 0.565 / 1.036 |
| Scroll, 10,000 messages | 232.275 / 451.740 | 10.823 / 250.925 | 224.093 / 443.037 | 0.895 / 240.223 |
| Typing, 250 messages | 8.703 / 9.043 | 8.978 / 9.258 | 0.254 / 0.347 | 0.266 / 0.322 |
| Typing + older page, 250 messages | 8.824 / 9.613 | 8.787 / 9.463 | 0.241 / 0.295 | 0.245 / 0.308 |
| Resize, 250 messages | 236.512 / 246.828 | 9.830 / 10.625 | 226.906 / 237.434 | 0.389 / 0.570 |
| Switch chats, 50 messages | 457.993 / 551.927 | 246.808 / 254.351 | 448.370 / 542.554 | 237.249 / 243.690 |
| Latin-only scroll, 250 messages | 9.726 / 11.151 | 8.454 / 10.020 | 1.443 / 2.125 | 0.403 / 1.053 |
| Latin-only switch, 50 messages | 11.687 / 12.637 | 9.465 / 10.433 | 2.182 / 2.786 | 1.221 / 1.532 |

### Synthetic process CPU and memory

CPU is cumulative process seconds for the run, with 10 ms resolution.
RSS and peak RSS are in KiB.

| Scenario | CPU before → after (s) | RSS / peak before | RSS / peak after |
| --- | ---: | ---: | ---: |
| Startup, login screen | 0.00 → 0.00 | 9,104 / 15,740 | 8,992 / 15,356 |
| Scroll, 100 messages | 13.02 → 3.18 | 226,196 / 232,524 | 225,884 / 232,120 |
| Scroll, 250 messages | 14.48 → 2.23 | 233,380 / 233,380 | 226,120 / 232,288 |
| Scroll, 1,000 messages | 12.08 → 0.83 | 233,780 / 233,780 | 233,132 / 233,132 |
| Scroll, 10,000 messages | 13.67 → 3.26 | 236,504 / 236,504 | 229,372 / 236,076 |
| Typing, 250 messages | 1.04 → 0.84 | 227,020 / 233,368 | 226,916 / 232,988 |
| Typing + older page, 250 messages | 1.02 → 0.81 | 226,472 / 232,668 | 226,732 / 233,224 |
| Resize, 250 messages | 13.26 → 0.88 | 226,256 / 232,864 | 226,256 / 232,744 |
| Switch chats, 50 messages | 25.72 → 13.50 | 226,056 / 232,336 | 225,328 / 231,904 |
| Latin-only scroll, 250 messages | 0.56 → 0.50 | 19,812 / 19,812 | 19,664 / 19,664 |
| Latin-only switch, 50 messages | 0.68 → 0.54 | 12,340 / 18,896 | 19,292 / 19,292 |

At 250 stress messages the median scroll iteration took about 23 times less
wall time. CPU work fell by approximately 85%. RSS varied with font loading
and screenshot buffers. The upper bounds on widget and message counts stayed
the same. In all scroll runs the busiest sampled frame contained at most 12
message rows plus two spacers, even when 10,000 messages were loaded. Each
scroll run performed 100 layouts and emitted 45 history viewport messages.
The optimized build did less text work per pass.

For the 250-message scroll, median event dispatch was 0.068 → 0.022 ms,
root view plus diff was 0.002 → 0.002 ms, draw preparation was
0.035 → 0.022 ms, and screenshot rasterization was 8.282 → 9.569 ms.
The rasterization timings varied across runs. The Latin-only control uses
substantially less memory in both builds. The stress tail still exceeds
100 ms on some frames entering long formatted messages. Typing and
startup show no consistent improvement.

A second paired run of the 250-message stress scroll gave 230.172 →
9.947 ms total p50, 448.236 → 226.452 ms total p95, and 14.16 → 2.14 seconds
of process CPU. Its RSS was 233,980 → 225,684 KiB and peak RSS
233,980 → 231,424 KiB.

### Native measurements still open

The native replay runner now records input and app markers, optional
compositor presentation timestamps, TDLib and iced warning counts, and
process CPU/RSS on one timeline. Its reporting pipeline was checked with
controlled timestamps. The sandbox could neither reach the desktop display
nor start an Xvfb server, so there is no new native baseline. The
authenticated Test DC measurements and one-hour RSS still require a local
desktop run. See the [native replay guide](performance-guide.md#phase-75-native-replay-and-event-logs).

| Metric | Before | After | Constraint |
| --- | --- | --- | --- |
| Cold process start, first presented frame and first usable input | Not measured | Not measured | No usable X11 or Wayland session in the sandbox. |
| Idle CPU, redraw frequency and background CPU | Not measured | Not measured | Requires an open native window and settled TDLib session. |
| Frame intervals, 60 Hz pacing and key-to-present input latency | Not measured | Not measured | The probe rasterizes offscreen and does not present frames. |
| Login and backend latency, RSS after login and after opening a chat | Not measured | Not measured | No authenticated Test-DC run. |
| After one hour, RSS and growth relative to Telegram Desktop | Not measured | Not measured | Requires matching native sessions and account workloads. |
| Current wgpu comparison | Not measured | Not measured | No usable display or exposed GPU device. |

The next native pass should measure those scenarios, compare text fallback
with matching fonts installed, and profile the remaining first-layout cost.
The prior renderer decision remains in
[0002-renderer.md](decisions/0002-renderer.md). See the
[investigation](performance-investigation.md) for causal checks and limits.


## Static media previews (Phase 8.2)

Only intersecting history rows request preview images, with up to 12 distinct
sources in the viewport and two requests in flight. Remote files and local
reads are limited to 128 KiB per thumbnail. JPEG and WebP decoding runs off
the UI thread and is limited to 320 × 320 pixels. A full cache holds at most
4.69 MiB of RGBA data. Tiny-skia may hold a separate raster copy for rendering.
Switching chats discards the application's preview cache. TDLib manages
thumbnail files on disk.

The existing headless text-history check with 250 messages reported 0.248 ms
per layout-and-draw iteration and 15,836 KiB RSS in one run with the feature
compiled in. The media rendering test confirmed that a decoded preview paints
without changing the placeholder's layout bounds.

Authenticated test-DC RSS after login, after opening a media chat, and after an
hour remains to be measured.

## Document downloads (Phase 8.3)

Only explicit downloads are queued. The worker rechecks the message’s save
permission before starting the transfer. One transfer can run at a time,
with progress checks while it is active. Saving uses a 64 KiB buffer in a blocking
worker and publishes the finished file without overwriting an existing name.
This slice adds no periodic work when idle. Authenticated Test DC download
latency and RSS after login, opening a chat, and one hour remain unmeasured.

## Desktop notifications (Phase 9.1)

The Linux integration performs settings lookups for incoming events only.
It bounds concurrent lookups to 12 and system notification deliveries to
four, with no idle polling or retained message bodies. Authenticated Test DC
notification latency and RSS after login, opening a chat, and one hour remain
unmeasured.

## Chat and message search (Phase 9.2)

Search keeps one page in the UI, with up to 30 chat matches on the first
global page and up to 30 message matches per page. Editing or closing a
query cancels its worker. Navigating to a result loads at most 50 history
rows around its older edge and reuses the existing history paging paths.
Authenticated Test DC response times and RSS after login, opening a chat,
and one hour remain unmeasured.

## Chat folders (Phase 9.3)

The adapter coalesces folder metadata in one bounded snapshot. Selecting a
tab drops the previous chat and avatar list caches, retains the open chat,
and reuses the existing 150-row list window. Only the active list is paged.
Authenticated Test DC folder-switch latency and RSS after login, opening a
chat, and one hour remain unmeasured.

## Message links (Phase 9.4)

Text without links allocates no link targets. The renderer reuses the
message's styled runs and stores one target per clickable range, including
on edited captions. The app runs at most one browser launcher and keeps one
current Telegram link lookup. Authenticated Test DC link latency and RSS
after login, opening a chat, and one hour remain unmeasured.

### Synthetic scroll check after phases 8.3 and 9

Compared the previous main revision (`1598c00`) with the desktop integration
changes on the same Linux host using Rust stable 1.98 and the release
tiny-skia fixture. Each revision ran three times with 250 synthetic messages
and 50 frames. Values are the median of the three runs.

| Metric | Previous main | Desktop integration |
| --- | ---: | ---: |
| Total frame p50 | 10.125 ms | 10.202 ms |
| Total frame p95 | 11.661 ms | 11.686 ms |
| Layout p50 | 0.373 ms | 0.381 ms |
| RSS at end | 15,196 KiB | 15,540 KiB |
| Peak RSS | 21,680 KiB | 21,896 KiB |
| Maximum history children including spacers | 14 | 14 |

The fixture measures scrolling through synthetic history. An authenticated
Test DC session is still needed for after-login, open-chat, and one-hour RSS
and for live feature response times.

## Conversation UI polish

Arch Linux x86-64, Linux 7.3.6, Rust stable 1.98, iced 0.14 and tiny-skia.
The release builds used the same pinned dependencies and local TDLib 1.8.61.
The reference was `28c416c`. Noto Sans and the installed Noto CJK families
were available. The offscreen fixture used 1024 × 768 logical pixels at 1×
for timing, with separate visual checks at 150%.

### Headless

Medians of three independent runs. Each interactive run contributed 50
timed iterations. Startup contributed one sample per process. Layout and
offscreen raster/readback times are p50 / p95 in milliseconds.

| Scenario | Layout before → after | Raster before → after | End RSS before → after, KiB |
| --- | ---: | ---: | ---: |
| Startup | 0.291 / 0.291 → 0.476 / 0.476 | 5.938 / 5.938 → 7.977 / 7.977 | 9,728 → 10,144 |
| Scroll, 250 messages | 0.390 / 0.832 → 0.430 / 0.737 | 9.799 / 11.497 → 9.115 / 9.752 | 15,516 → 15,748 |
| Scroll, 10,000 messages | 0.699 / 1.262 → 0.855 / 1.524 | 9.868 / 10.704 → 9.189 / 10.522 | 19,812 → 20,680 |
| Resize | 0.356 / 0.554 → 0.483 / 1.172 | 10.234 / 11.325 → 9.117 / 10.561 | 15,712 → 16,088 |
| Typing | 0.184 / 0.244 → 0.206 / 0.309 | 9.186 / 9.658 → 8.528 / 9.320 | 25,952 → 24,244 |
| Typing + older page | 0.191 / 0.284 → 0.206 / 0.327 | 9.315 / 9.989 → 8.523 / 10.186 | 25,112 → 26,356 |
| Switch, mixed scripts | 0.826 / 1.030 → 0.886 / 1.158 | 9.565 / 10.161 → 8.596 / 9.223 | 22,400 → 22,996 |
| Switch, Latin-only | 0.677 / 0.872 → 0.822 / 1.240 | 9.376 / 10.474 → 9.283 / 9.802 | 20,608 → 21,360 |

The maximum measured history tree, including two spacers, changed from 14
to 13 children at 250 messages and stayed at 14 for 10,000 messages. The
first resize pass exceeded the layout target after adding width-based
ellipsis. Reusing shaped text and replacing two full-width decorative
shadows with rules brought the warm scenarios within the agreed tolerances.
Startup rasterization increased by about 2 ms with the new sign-in card.

### Native Linux

The XWayland replay used the repository runner with an XTest driver. One paired
run produced 24 wheel inputs, four chat switches, 22 typed keys, and five
resizes per build. This table reports input dispatch to the app's trace marker.
The run supplied no compositor presentation timestamps.

| Input | Matched before / after | p50 / p95 before, ms | p50 / p95 after, ms |
| --- | ---: | ---: | ---: |
| Wheel | 23 / 22 | 5.117 / 25.086 | 11.214 / 22.216 |
| Chat history ready | 4 / 4 | 6.414 / 6.778 | 6.464 / 6.733 |
| Typing | 22 / 22 | 0.589 / 0.834 | 0.579 / 0.751 |
| Resize | 5 / 5 | 16.938 / 19.821 | 14.630 / 15.974 |

After synthetic startup, RSS was 35,596 → 37,716 KiB. After switching to
the first loaded fixture chat it was 36,272 → 38,572 KiB. Peak RSS was
37,576 → 39,864 KiB. Four-second idle windows recorded zero CPU ticks
without editor focus in both builds. With editor focus the count changed
from one to two ticks, or 0.25% → 0.50% of one CPU core during that sample.
XDamage reported 1 notification in each unfocused window and 9 in each focused
window. These counts include the initial XDamage notification. Neither
process emitted replay warnings or dropped performance log records.

The native Wayland fixture also reached its ready marker with three surface
commits during startup in each build and zero commits during the four-second
settled interval. The compositor advertised presentation feedback and the
client recorded surface commits. Frame presentation timestamps were unavailable.

The 150% XWayland visual pass covered the composer, popup, and a delayed
search tooltip. Thirty-six XWayland cycles switched between popup and dock
and opened and closed the photo viewer. RSS rose from 45,044 KiB to 50,784 KiB
by the sixth cycle and ended at 50,800 KiB after a two-second settle. The last
30 cycles added 16 KiB to the resident set. This run used the extended photo
fixture. It reports process RSS and leaves heap object counts unmeasured.

### Test DC

Login, loading 50 real messages, and one-hour idle RSS require an authenticated
isolated Test DC environment. The synthetic fixture covers state and layout.
Test DC is still needed for server latency and live send, edit, delete,
forwarding, and file-transfer acceptance.

## Outgoing attachments

The composer keeps up to eight local paths. The picker and path validation run
on a worker thread, and TDLib reads upload data from disk. The headless layout
test checks that an
eight-file selection leaves room for history and send controls at the minimum
window size.

The synthetic typing fixture ended at 17,540 KiB RSS and peaked at
24,040 KiB. Its p95 frame time was 16.046 ms over 50 frames with 250
messages. This fixture measures the composer with no selected files.
Live upload latency and RSS after login, opening a chat, and one hour
remain unmeasured pending an authenticated Test DC run.

Attachment paste checks clipboard formats on a worker thread. Each helper
invocation has a deadline. Clipboard metadata and file lists are limited to
128 KiB, and a PNG is limited to 16 MiB. The worker reads one clipboard
attachment payload at a time and writes PNGs to private temporary files.
At most eight such files are staged across drafts and pending uploads.
Native clipboard latency remains unmeasured.

The image review decodes one PNG, JPEG, or WebP at a time off the UI thread.
Encoded input is limited to 32 MiB per file. The decoder has an 8192-pixel
limit per side and a 64 MiB allocation budget. Review thumbnails are at most
512 pixels per side, with up to eight thumbnails held while the review is
open. Photo uploads use temporary JPEGs limited to 1600 pixels on the
longest side. The lease for a selected upload remains active until TDLib
finishes with it. Live Test DC measurements remain pending.

### Everyday messaging and chat management

After adding reactions, the offscreen Linux tiny-skia test drew 250 synthetic
history messages and 50 chat rows. Mean layout and draw time was 0.150 ms
over 50 iterations and process RSS was 17,812 KiB. The fixture had no reaction
chips. Test DC login, an authenticated chat, and the one-hour run are unmeasured.

The final offscreen Linux tiny-skia run used the same 250-message,
50-dialog fixture. Mean layout and draw was 0.252 ms over 50 iterations
and process RSS was 17,724 KiB. These are individual samples from a run
without active downloads or voice capture.

The native X11 synthetic demo ran in a dedicated Xvfb display at 1024 × 768.
Process RSS was 46,880 KiB after the fixture opened and 49,404 KiB after
opening its group dialog. The smoke check opened the chat context menu
and mute-duration submenu. The synthetic demo never authenticates,
so no after-login or one-hour Test DC sample was taken.
