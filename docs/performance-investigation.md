# Phase 7.5 performance investigation

The baseline is revision `920345c`. See [perf.md](perf.md#phase-75--performance-optimization-i)
for the paired release measurements and [performance-guide.md](performance-guide.md)
for the commands.

## Confirmed causes

### Scrolling discarded the text state of rows still on screen

- **Symptom.** Scrolling a stress fixture with 250 loaded messages gave a
  median layout cost of 224 ms, with 12 message rows at most in the sampled
  frames. Frame preparation was slow even though the history was virtualized.
- **Initial hypothesis.** The virtualizer might construct most of the active
  message window on each gesture, or software rasterization might be too
  expensive.
- **Cause.** A wheel gesture changes the visible IDs and invalidates layout.
  The history widget then clears the entire column's state. iced's rich text
  stores its shaped paragraph in that state. A one-row shift could therefore
  cause several unchanged paragraphs to be shaped again. The fixed-viewport
  Phase 7 probe kept the same IDs and missed this path. Screenshot
  rasterization took about 8 ms at the median of the same stress run.
- **Fix.** In `src/ui/components/history.rs`, reconcile the visible column
  state by message ID before iced's positional diff. Drop state as rows leave
  the viewport and clear it when the active chat changes. Read boundaries,
  spacers, variable heights, and the scroll anchor still use the same layout.
- **Isolation.** Reusing the state of overlapping rows alone reduced the
  250-message median layout from 223.716 to 0.538 ms. The p95 layout
  remained 223.474 ms. The test also verifies that entering rows receive
  their own state.

### Height measurement prepared text a second time

- **Symptom.** With row identity alone, resize and switching still had median
  layout costs of 205.944 and 436.796 ms in the stress fixture.
- **Cause.** When the height cache missed or the width changed, the virtualizer
  measured each candidate row in a temporary iced tree. That discarded the
  shaped paragraph, which the real column could then have to build again.
  Changing bounds on an existing rich paragraph can reuse its shaped text.
- **Fix.** In `src/ui/components/history.rs`, measure an overlapping row
  using its existing state. Transfer the state prepared by the measurement
  pass for a newly visible row to the real column. The stored height still
  uses the existing width and content validity checks.
- **Retest.** See the resize and switch rows in the performance table.
  Median resize layout fell from 226.906 to 0.389 ms. Median switch layout
  fell from 448.370 to 237.249 ms. Switching still shapes the new chat's
  visible text. The renderer also
  still has to shape a rich message when it first enters the viewport with
  no prepared state.

Telegram Desktop associates view state with individual messages, locates the
visible range with binary search, and supports repainting individual items.
Keeping the visible messages' state by ID is the equivalent in this iced
layout. [Telegram Desktop history list](https://github.com/telegramdesktop/tdesktop/blob/dev/Telegram/SourceFiles/history/history_inner_widget.cpp)

## Examined paths

- **Virtualization and memory.** Phase 7.4 bounds the open history to 250
  messages and the dialog cache to 150 entries, plus the existing pins.
  Scrolling still computes offsets over the loaded window and builds only
  the rows it needs. The stress fixture can bypass the history cap, and its
  1,000- and 10,000-message cases demonstrate bounded row count. The offset
  vector and original message storage still scale with the number loaded.
  The change retains no additional offscreen paragraphs or closed-chat
  state. Phase 7's height cache and backend cache limits still apply.
- **Composer and resize.** iced builds the application view in response to
  messages and can relayout independently. `responsive` creates the
  workspace subtree in layout, so the reported root build plus diff time
  excludes the subtree construction. The composer edits are local iced
  editor actions. After warmup, they reuse visible history paragraphs.
  There was no measured reason to cache draft text or restructure the
  sidebar. The resize scenario checks width-dependent text reflow.
- **Text and replies.** Unformatted message and resolved reply text can be
  borrowed from the model. Rich text builds styled spans from the
  normalized runs. Spoilers and metadata can allocate during construction.
  In this workload the expensive part was shaping rich text in layout.
  There was no isolated evidence for a reply-only change, a grouping
  change, or removing normal formatting.
- **Backend and switching.** The app drops the old Rust history and issues
  an iced task to open the next chat. TDLib closes the previous chat, opens
  the new one, and requests the latest page on its dedicated supervisor.
  Older and newer page requests use background work, are bounded to 50
  messages per page, and have one in-flight request for the open chat.
  Reply lookup and message mapping run outside UI callbacks. The adapter
  synchronizes creation before the window starts, and its receive thread
  waits in TDLib. No disk or network operations were found in the iced
  `update` or `view` paths. Native TDLib timing and the cost of reopening a
  previously selected chat were not measured.
- **Idle and rendering.** The project subscribes to backend and focus
  events, with extra input listeners when an overlay or edit is active.
  There is no periodic application timer or frame subscription. iced
  schedules a 500 ms caret blink when the editor and window are focused.
  tiny-skia compares damage on a native surface. The headless probe draws
  a screenshot with full rasterization and readback, so it cannot measure
  compositor damage, native frame pacing, or idle CPU usage.
- **Environment and hypotheses.** `perf` was unavailable, and GDB could
  not use `ptrace`. Timings isolate work at the iced widget and renderer
  boundaries. Fontconfig reported no Japanese-capable font. The cost
  distribution and iced/cosmic-text source are consistent with expensive
  fallback for the mixed-script fixture. A controlled comparison with and
  without a matching font is still needed to quantify that contribution.
  Replacing the Greek and Japanese text with Latin text brought optimized
  switch p95 from 254.351 to 10.433 ms in the control. That establishes a
  workload effect but cannot isolate the cost of Japanese fallback from
  script-dependent shaping. The stress RSS also includes loaded fonts,
  the test runner, and pixel buffers. Heap attribution and a one-hour run
  are still pending.
  Native windows and a hardware-backed wgpu comparison were unavailable
  in this environment.

## Regression coverage

The test suite exercises app-level login state transitions, dialog loading,
chat switches, history paging and stale results, viewport anchoring and
right-click coordinates, optimistic sending, replies, editing, deletion,
forwarding, read boundaries, formatted spans, and spoilers. Headless layout
tests cover both themes and the minimum, default, and wide window sizes.
All six before and after captures matched byte-for-byte.
The authorization and forwarding cases use simulated backend responses.
Authenticated Test-DC end-to-end verification remains pending.
