# Measuring UI performance on Linux

Use the same release build, renderer, display backend, window size, scale,
font set, and history fixture for both revisions. On Arch Linux use a stable
Rust toolchain and the local TDLib installation required by the pinned crate.
Supply your installation paths when building or launching the binary.

```sh
export LOCAL_TDLIB_PATH="$HOME/.local/tdlib"
export LD_LIBRARY_PATH="$LOCAL_TDLIB_PATH/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
cargo +stable fmt --check
cargo +stable clippy --locked --all-targets -- -D warnings
cargo +stable test --release --locked
```

## Synthetic layout and scrolling

```sh
for count in 100 250 1000 10000; do
  UI_PERF_SCENARIO=scroll UI_PERF_MESSAGES="$count" \
    cargo +stable test --release --locked measure_interactive_ui -- --ignored --nocapture
done
UI_PERF_SCENARIO=typing UI_PERF_MESSAGES=250 cargo +stable test --release --locked measure_interactive_ui -- --ignored --nocapture
UI_PERF_SCENARIO=typing-page UI_PERF_MESSAGES=250 cargo +stable test --release --locked measure_interactive_ui -- --ignored --nocapture
UI_PERF_SCENARIO=resize UI_PERF_MESSAGES=250 cargo +stable test --release --locked measure_interactive_ui -- --ignored --nocapture
UI_PERF_SCENARIO=switch UI_PERF_MESSAGES=50 cargo +stable test --release --locked measure_interactive_ui -- --ignored --nocapture
UI_PERF_SCENARIO=startup UI_PERF_MESSAGES=0 cargo +stable test --release --locked measure_interactive_ui -- --ignored --nocapture
```

The probe runs the production widgets and simulated backend messages. It
reports event handling, root view and diff, layout, draw preparation, and
screenshot rasterization separately. Compare the median and p95 per stage,
layout passes, maximum history children, process CPU ticks, RSS, and peak RSS.
Two spacer nodes are included in the history child count. The deliberately
long formatted text includes Japanese characters and can exercise font
fallback. Set `UI_PERF_LATIN_ONLY=1` to compare a similarly sized formatted
Latin string. Record `fc-match sans-serif` and `fc-list :lang=ja` when
comparing results. A separate stationary benchmark is useful for quick checks.

```sh
UI_PERF_MESSAGES=250 cargo +stable test --release --locked measure_scrolling_at_scale -- --ignored --nocapture
UI_BASELINE_DIR=/tmp/tg-screens cargo +stable test --release --locked capture_visual_baseline -- --ignored
```

To reproduce the Phase 7.5 comparison in a writable Git checkout, create a
detached worktree at `920345c` and apply the probe from this revision. Build
each worktree with the same flags. Keep each checkout's build directory
separate.

```sh
baseline=$(mktemp -d /tmp/tg-baseline.XXXXXX)
git worktree add --detach "$baseline" 920345c
git diff 920345c HEAD -- src/ui/visual.rs | git -C "$baseline" apply -
```

Compare one scenario at a time and repeat when p95 changes appreciably.
Timing probes are ignored by the normal test suite. Use assertions for
geometry, cache bounds, and interaction behavior.

## Native startup, CPU, and memory

Build first. Timing `cargo run` can capture compilation and Cargo startup.

```sh
cargo +stable build --release --locked
./target/release/tg-desktop-rs &
pid=$!
ps -o pid,comm,rss,%cpu -p "$pid"
awk '/^(VmRSS|VmHWM):/' "/proc/$pid/status"
pidstat -u -r -t -p "$pid" 1 10
perf stat -p "$pid" -e task-clock,context-switches -- sleep 10
```

`pidstat` comes from Arch's `sysstat` package and `perf` from `perf`.
Where perf counters are unavailable, calculate idle CPU from the change
in user and system ticks in `/proc/<pid>/stat` divided by `getconf CLK_TCK`
and the elapsed time. State whether the composer has focus. The focused
editor's caret blinking schedules frames. Test a settled window both with
and without focus, and again while receiving ordinary updates.

Record process start, first presented frame, the first usable input, and
the arrival of an authenticated chat list separately. Record server
latency alongside app update and layout when opening a chat. Capture RSS
after login, after opening a chat, and after one hour. Use a secondary
Test-DC session and keep logs free of chat contents and credentials.
The RSS script tracks increases relative to the first sample.

```sh
scripts/check-rss.sh "$pid" 16384 3600 60
perf record -F 99 -g -p "$pid" -- sleep 15
perf report
```

Here 16,384 KiB is an example growth threshold. Choose a threshold for
the workload and record it. For symbolized stacks use
`CARGO_PROFILE_RELEASE_DEBUG=1 cargo +stable build --release --locked`
for both revisions. GNU `/usr/bin/time -v ./target/release/tg-desktop-rs`
from Arch's `time` package records peak RSS over the process lifetime.

For frame pacing, replay the same scroll, typing, and resize gestures on an
actual session. Record input and presented frame timestamps with the display
compositor's facilities and report frame intervals separately from UI CPU
time. On a 60 Hz display look for intervals exceeding 16.7 ms. If the
process uses little CPU during a stall, inspect waits and thread activity
using `perf sched` where permitted. If a CPU core is busy, use stack samples
to distinguish state updates, text shaping, layout, and rasterization.
iced 0.14 offers debug instrumentation behind its `debug` feature. Use it
in a disposable profiling build, and repeat timing comparisons with the
regular release configuration.

## Comparing renderers and reviewing UI changes

For a renderer experiment, use separate checkouts and a real display with a
working GPU. Keep the production manifest and lockfile pinned. In the
experimental checkout enable iced's `wgpu` feature using
`cargo +stable build --release --features iced/wgpu`, using the existing
iced version. In that build run `ICED_BACKEND=tiny-skia ./target/release/tg-desktop-rs`
for the software test and clear `ICED_BACKEND` for automatic selection.
Check the selected adapter and label any software fallback results. Compare idle CPU, peak and steady-state RSS, per-frame
CPU, presentation intervals, and input latency with the same display,
font set, dimensions, and account fixture. See the original
[renderer decision](decisions/0002-renderer.md).

When adding UI components, keep `view` read-only and put Telegram I/O in
asynchronous tasks. Keep text borrowed where the model already owns it.
Reuse widget state by stable ID, and check that width, theme and content
changes still invalidate the appropriate geometry. Bound both the data
window and render state, and check which objects drop when switching chats.
Check append, prepend, deletion, spoilers, long replies, theme changes and
narrow windows as well as the happy path.

## Phase 7.5 native replay and event logs

Run this on a local desktop. The built-in replay uses X11 and the system
`xdotool` command. Keep the window visible, avoid interacting with the desktop
during the replay, and use a 1024 × 768 client area at 1× scale.

```sh
scripts/check-ui-perf.sh --out /tmp/tg-ui-replay --refresh-hz 60
```

The script builds the pinned release binary with the opt-in `native-perf`
feature. The fixture opens 50 dialogs and a 250-message history in the regular
iced window, feeds synthetic history on chat switches, and starts no TDLib
client. The input sequence measures settled idle, wheel scrolls, chat switches,
composer keystrokes and resizing. Run with `UI_PERF_LATIN_ONLY=1` to control
for the mixed-script history. On XWayland label the result XWayland. For
a native Wayland replay, pass a compositor-specific `--driver /path/to/driver`.
The driver receives `UI_PERF_PID`, `UI_PERF_MODE`, `UI_PERF_INPUT_CSV` and
`UI_PERF_FRAMES_CSV`. Write inputs to the supplied path with the CSV header
`input_ns,action` and actions `scroll`, `switch`, `typing` and `resize`.
Timestamp each input at dispatch. Leave time for the last action and flush the
files before exiting. With the built-in X11 driver the timestamp includes
launching the xdotool command.

For frame pacing, export **presentation feedback for the app surface** from
the compositor into a CSV with the single column `presented_ns`. Pass the
export with `--frames /path/to/frames.csv`, or let the custom driver populate
`UI_PERF_FRAMES_CSV`. Inputs and presentation use Unix epoch nanoseconds.
If the compositor clock is monotonic, take an epoch/monotonic anchor on the
same machine and convert each timestamp with
`epoch_ns = anchor_epoch_ns + (presentation_ns - anchor_monotonic_ns)`.
Capture from launch through the end of replay. The runner leaves presentation
metrics unset when no display trace is supplied.

Each run writes `timeline.jsonl` and `summary.json`. The report counts
coincident iced subscription saturation, TDLib queue recovery, rate limiting,
and stale calloop source warnings by action. A TDLib queue recovery warning
can represent several dropped updates. The timeline distinguishes raw TDLib
warnings timestamped on capture from timestamped application logs. It records
no raw log lines, credentials, chat identifiers, or message contents.
Profiling runs send formatted tracing records through a bounded queue to
a logging thread. If the queue drops records, the report flags the run as
incomplete.

The report gives matched sample counts, median, p95, and maximum. For switching,
it separates input to chat selection from input to history ready and the time
spent loading in the TDLib adapter. Candidate input-to-presentation pairs
require an app marker and a subsequent presentation for the surface before
the next action or one second, whichever comes first. The compositor trace
cannot prove that a specific frame contains the visual response. Compare the
matched counts alongside timings, particularly during bursts where events may
coalesce. Frame-pacing intervals cover consecutive presentations during the
scroll, typing, and resize bursts, against the refresh period passed on the
command line. Check the observed input cadence alongside those intervals
because the app redraws in response to events.

Run the real backend from a directory with a dedicated Test DC `config.toml`
(`test_dc = true` and a separate `data_dir`) and Test DC credentials in the
environment or its local `.env`.

```sh
/path/to/tg-desktop-rs/scripts/check-ui-perf.sh --test-dc --out /tmp/tg-ui-test-dc
```

Complete login, open a chat, and leave the app running for at least an hour
after opening it. The default 65-minute capture allows five minutes for those
steps. Use `--duration` to extend the run, or shorten it for a smoke check.
The report includes the first available RSS sample after authorization,
dialog loading, history loading, and one hour after first history load.
With an existing session the report measures startup to authorization ready.
A fresh session also measures the time from the last auth submission. Use
`--inputs` and `--frames` to correlate manually recorded actions and display
feedback for this run. Avoid repeating operations during `FLOOD_WAIT`.
