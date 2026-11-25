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
