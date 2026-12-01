"""Drive a native release window and correlate input, presentation and warnings."""

import argparse
import bisect
import csv
import datetime
import json
import math
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
TITLE = "tg-desktop-rs performance fixture"
ACTIONS = {
    "scroll": "scroll_applied",
    "switch": "history_ready",
    "typing": "typing_applied",
    "resize": "resize_seen",
}
WARNINGS = {
    "iced_subscription_full": ("iced_futures::subscription::tracker", "kind: Full"),
    "tdlib_queue_overflow": ("TDLib update queue overflowed",),
    "tdlib_flood_wait": ("420", "FLOOD_WAIT_"),
    "calloop_stale_source": ("calloop", "event for non-existent source"),
}
TIMESTAMP = re.compile(r"^\d{4}-\d{2}-\d{2}T\S+Z")
TRACE = re.compile(r"tg_desktop_rs::perf: event=\"([a-z_]+)\"(?: elapsed_us=(\d+) ok=(true|false))?")
LOG_LOSS = re.compile(r'tg_desktop_rs::perf: event="perf_log_dropped" count=(\d+)')
NANOSECONDS = 1_000_000_000


def log_events(process, events):
    for line in process.stdout:
        loss = LOG_LOSS.search(line)
        if loss:
            events.append({"ns": time.time_ns(), "event": "perf_log_dropped",
                           "count": int(loss[1]), "clock": "log_received"})
            continue
        trace = TRACE.search(line)
        warning = next(
            (name for name, required in WARNINGS.items() if all(part in line for part in required)),
            None,
        )
        if not trace and not warning:
            continue
        stamp = TIMESTAMP.match(line)
        timestamp = (
            int(datetime.datetime.fromisoformat(stamp[0]).timestamp() * NANOSECONDS)
            if stamp else time.time_ns()
        )
        if trace:
            name, elapsed, ok = trace.groups()
            event = {"ns": timestamp, "event": name}
            if elapsed is not None:
                event.update(elapsed_us=int(elapsed), ok=ok == "true")
        else:
            event = {"ns": timestamp, "event": warning}
            if stamp is None:
                event["clock"] = "log_received"
        events.append(event)


def sample_process(pid):
    proc = Path("/proc") / str(pid)
    stat = (proc / "stat").read_text().rsplit(") ", 1)[1].split()
    status = (proc / "status").read_text()
    memory = dict(re.findall(r"^(VmRSS|VmHWM):\s+(\d+) kB$", status, re.M))
    return {
        "ns": time.time_ns(),
        "event": "process",
        "cpu_ticks": int(stat[11]) + int(stat[12]),
        "rss_kib": int(memory["VmRSS"]),
        "hwm_kib": int(memory["VmHWM"]),
    }


def x11_actions(events, pid, stopping, refresh_hz):
    def xdo(*args, capture=False):
        if stopping.is_set():
            raise InterruptedError("X11 replay stopped")
        return subprocess.run(
            ["xdotool", *map(str, args)], check=True, timeout=5,
            text=True, stdout=subprocess.PIPE if capture else subprocess.DEVNULL,
        ).stdout

    window = xdo("search", "--sync", "--onlyvisible", "--all", "--pid", pid, "--name",
                 f"^{TITLE}$", capture=True).splitlines()[0]
    geometry = dict(line.split("=", 1) for line in
                    xdo("getwindowgeometry", "--shell", window, capture=True).splitlines())
    width, height = int(geometry["WIDTH"]), int(geometry["HEIGHT"])
    if (width, height) != (1024, 768):
        raise RuntimeError(f"X11 replay requires a 1024×768 client area, found {width}×{height}")

    def move(x, y):
        xdo("mousemove", "--sync", "--window", window, x, y)

    def confirm_focus():
        if xdo("getwindowfocus", capture=True).strip() != window:
            raise RuntimeError("the fixture lost input focus")

    def action(name, *command):
        if command[0] != "windowsize":
            confirm_focus()
        events.append({"ns": time.time_ns(), "event": "input", "action": name})
        xdo(*command)

    def burst(name, *command):
        deadline = time.monotonic()
        for _ in range(40):
            action(name, *command)
            deadline += 1 / refresh_hz
            stopping.wait(max(0, deadline - time.monotonic()))

    xdo("windowraise", window)
    xdo("windowfocus", "--sync", window)
    time.sleep(1)
    events.append({"ns": time.time_ns(), "event": "idle_start"})
    time.sleep(3)
    events.append({"ns": time.time_ns(), "event": "idle_end"})

    move(680, 370)
    burst("scroll", "click", "--delay", 0, 4)
    time.sleep(0.5)

    for _ in range(4):
        for y in (94, 34):
            move(120, y)
            action("switch", "click", 1)
            time.sleep(0.35)

    move(640, 748)
    confirm_focus()
    xdo("click", 1)
    burst("typing", "key", "--delay", 0, "x")

    for width in (970, 920, 990, 1024) * 3:
        action("resize", "windowsize", window, width, 768)
        time.sleep(0.050)


def read_events(path, *, frames=False):
    with Path(path).open(newline="") as source:
        rows = csv.DictReader(source)
        columns = ["presented_ns"] if frames else ["input_ns", "action"]
        if rows.fieldnames != columns:
            raise ValueError(f"{path} must have header {','.join(columns)}")
        for row in rows:
            timestamp = int(row[columns[0]])
            if timestamp <= 0:
                raise ValueError(f"{path} has a nonpositive timestamp")
            if frames:
                yield {"ns": timestamp, "event": "presented"}
            elif row["action"] in ACTIONS:
                yield {"ns": timestamp, "event": "input", "action": row["action"]}
            else:
                raise ValueError(f"{path} has unknown action {row['action']!r}")


def ms(ns):
    return round(ns / 1_000_000, 3)


def distribution(values):
    if not values:
        return {"count": 0}
    values = sorted(values)
    return {
        "count": len(values),
        "median_ms": ms((values[(len(values) - 1) // 2] + values[len(values) // 2]) / 2),
        "p95_ms": ms(values[math.ceil(len(values) * 0.95) - 1]),
        "max_ms": ms(values[-1]),
    }


def summarize(events, refresh_hz):
    by_name = {}
    inputs = []
    for event in events:
        by_name.setdefault(event["event"], []).append(event)
        if event["event"] == "input":
            inputs.append(event)

    def stamps(name):
        return [event["ns"] for event in by_name.get(name, [])]

    frames = stamps("presented")
    totals = {name: len(stamps(name)) for name in WARNINGS}
    for name in (*ACTIONS.values(), "switch_applied"):
        totals[name] = len(stamps(name))

    result = {
        "presentation_samples": len(frames),
        "events": totals,
        "perf_log_records_dropped": sum(event["count"] for event in by_name.get("perf_log_dropped", [])),
        "actions": {},
        "milestones": {},
        "backend_open": distribution([
            event["elapsed_us"] * 1000
            for event in by_name.get("backend_open_finish", []) if event["ok"]
        ]),
        "backend_open_failures": sum(
            not event["ok"] for event in by_name.get("backend_open_finish", [])
        ),
    }

    # Match only within each action's window. A coalesced or late input remains
    # visible as unmatched instead of borrowing a later action's response.
    for name, app_event in ACTIONS.items():
        app_times = stamps(app_event)
        app_delays, switch_delays, frame_delays, frame_intervals = [], [], [], []
        switch_times = stamps("switch_applied") if name == "switch" else []
        warning_times = {warning: stamps(warning) for warning in WARNINGS}
        input_intervals = []
        burst_start = None
        warning_counts = dict.fromkeys(WARNINGS, 0)
        action_count = 0
        for index, action in enumerate(inputs):
            if action["action"] != name:
                continue
            action_count += 1
            timestamp = action["ns"]
            stop = min(timestamp + NANOSECONDS,
                       inputs[index + 1]["ns"] if index + 1 < len(inputs) else math.inf)
            pos = bisect.bisect_left(app_times, timestamp)
            applied = app_times[pos] if pos < len(app_times) and app_times[pos] < stop else None
            if applied is not None:
                app_delays.append(applied - timestamp)
            if name == "switch":
                accepted = bisect.bisect_left(switch_times, timestamp)
                if accepted < len(switch_times) and switch_times[accepted] < stop:
                    switch_delays.append(switch_times[accepted] - timestamp)
            if applied is not None:
                pos = bisect.bisect_left(frames, applied)
                if pos < len(frames) and frames[pos] < stop:
                    frame_delays.append(frames[pos] - timestamp)

            if name != "switch":
                if burst_start is None:
                    burst_start = timestamp
                following = inputs[index + 1] if index + 1 < len(inputs) else None
                if (following is None or following["action"] != name
                        or following["ns"] - timestamp >= NANOSECONDS // 4):
                    active = frames[bisect.bisect_left(frames, burst_start):
                                    bisect.bisect_right(frames, timestamp)]
                    frame_intervals.extend(later - earlier for earlier, later in zip(active, active[1:]))
                    burst_start = None
                else:
                    input_intervals.append(following["ns"] - timestamp)

            for warning, times in warning_times.items():
                warning_counts[warning] += (
                    bisect.bisect_left(times, stop) - bisect.bisect_left(times, timestamp)
                )
        budget = NANOSECONDS / refresh_hz
        result["actions"][name] = {
            "inputs": action_count,
            "active_input_intervals": distribution(input_intervals),
            "input_to_app": distribution(app_delays),
            "input_to_first_candidate_presentation": distribution(frame_delays) if frames else None,
            "active_frame_intervals": distribution(frame_intervals) if frames else None,
            "intervals_over_budget": sum(interval > budget for interval in frame_intervals)
            if frames and frame_intervals else None,
            "warnings": warning_counts,
        }
        if name == "switch":
            result["actions"][name]["input_to_switch_accepted"] = distribution(switch_delays)

    launch = stamps("launch")
    if launch and frames:
        first = bisect.bisect_left(frames, launch[0])
        if first < len(frames):
            result["milestones"]["launch_to_first_presentation_ms"] = ms(frames[first] - launch[0])
    start = stamps("start")
    if start:
        for name in ("fixture_ready", "auth_ready", "dialogs_ready", "history_ready", "presented"):
            timestamps = stamps(name)
            pos = bisect.bisect_left(timestamps, start[0])
            if pos < len(timestamps):
                result["milestones"][f"start_to_{name}_ms"] = ms(timestamps[pos] - start[0])
    ready = stamps("auth_ready")
    submitted = stamps("auth_submit")
    if ready and submitted:
        previous = bisect.bisect_right(submitted, ready[0])
        if previous:
            result["milestones"]["last_auth_submit_to_ready_ms"] = ms(ready[0] - submitted[previous - 1])

    samples = by_name.get("process", [])
    times = [sample["ns"] for sample in samples]
    if samples:
        result["peak_rss_kib"] = max(sample["hwm_kib"] for sample in samples)
        for milestone in ("fixture_ready", "auth_ready", "dialogs_ready", "history_ready"):
            reached = stamps(milestone)
            if reached:
                sample_index = bisect.bisect_left(times, reached[0])
                if sample_index < len(samples):
                    result["milestones"][f"rss_after_{milestone}_kib"] = samples[sample_index]["rss_kib"]
        history = stamps("history_ready")
        if history:
            one_hour = bisect.bisect_left(times, history[0] + 3600 * NANOSECONDS)
            if one_hour < len(samples):
                result["milestones"]["rss_one_hour_after_open_kib"] = samples[one_hour]["rss_kib"]
        idle_start, idle_end = stamps("idle_start"), stamps("idle_end")
        if idle_start and idle_end:
            begin = bisect.bisect_left(times, idle_start[0])
            end = bisect.bisect_right(times, idle_end[0]) - 1
            if begin < end:
                elapsed = (times[end] - times[begin]) / NANOSECONDS
                ticks = samples[end]["cpu_ticks"] - samples[begin]["cpu_ticks"]
                result["idle_cpu_percent_of_one_core"] = round(100 * ticks / os.sysconf("SC_CLK_TCK") / elapsed, 2)
    return result


def run(args, output, start_dir):
    env = os.environ.copy()
    env.pop("TG_PERF_FIXTURE", None)
    env.pop("TG_PERF_TEST_DC", None)
    env.update(RUST_LOG="warn,tg_desktop_rs::perf=debug", NO_COLOR="1")
    if args.test_dc:
        env["TG_PERF_TEST_DC"] = "1"
    else:
        env["TG_PERF_FIXTURE"] = "1"
        if not args.driver:
            env.pop("WAYLAND_DISPLAY", None)
            env.pop("WAYLAND_SOCKET", None)

    binary = args.binary
    if binary is None:
        binary = ROOT / "target" / "release" / "tg-desktop-rs"
        build = ["cargo", "+stable", "build", "--release", "--locked", "--target-dir",
                 str(ROOT / "target"), "--features", "native-perf"]
        subprocess.run(build, cwd=ROOT, check=True, timeout=600)

    events = [{"ns": time.time_ns(), "event": "launch"}]
    app = subprocess.Popen(
        [binary], cwd=start_dir if args.test_dc else output, env=env,
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace",
    )
    reader = threading.Thread(target=log_events, args=(app, events))
    reader.start()
    driver = None
    driver_errors = []
    stopping = threading.Event()

    def replay():
        try:
            x11_actions(events, app.pid, stopping, args.refresh_hz)
        except (OSError, subprocess.SubprocessError, ValueError, RuntimeError, IndexError) as error:
            if not stopping.is_set():
                driver_errors.append(str(error))

    replay_thread = None
    try:
        if args.driver:
            driver_env = os.environ | {
                "UI_PERF_PID": str(app.pid),
                "UI_PERF_INPUT_CSV": str(output / "driver-input.csv"),
                "UI_PERF_FRAMES_CSV": str(args.frames or output / "driver-frames.csv"),
                "UI_PERF_MODE": "test-dc" if args.test_dc else "fixture",
            }
            driver = subprocess.Popen([args.driver], env=driver_env, cwd=start_dir)
        elif not args.test_dc:
            replay_thread = threading.Thread(target=replay)
            replay_thread.start()
        else:
            print("Complete Test DC login, open a chat and leave the window open for sampling.",
                  file=sys.stderr, flush=True)

        deadline = time.monotonic() + args.duration
        while app.poll() is None and time.monotonic() < deadline:
            try:
                events.append(sample_process(app.pid))
            except (FileNotFoundError, KeyError, ProcessLookupError):
                if app.poll() is not None:
                    break
            if driver and driver.poll() is not None:
                if driver.returncode:
                    driver_errors.append(f"input driver exited with status {driver.returncode}")
                    break
                if not args.test_dc:
                    time.sleep(0.5)
                    break
            if replay_thread and not replay_thread.is_alive():
                break
            time.sleep(0.25 if not args.test_dc else 1.0)
        if replay_thread and replay_thread.is_alive() and app.poll() is None:
            driver_errors.append("X11 replay exceeded the run duration")
        if driver and not args.test_dc and driver.poll() is None and app.poll() is None:
            driver_errors.append("custom driver exceeded the run duration")
        if app.poll() not in (None, 0):
            driver_errors.append(f"app exited with status {app.returncode}; check display and Test DC config")
    except KeyboardInterrupt:
        driver_errors.append("capture interrupted")
    finally:
        stopping.set()
        if app.poll() is None:
            app.terminate()
            try:
                app.wait(timeout=5)
            except subprocess.TimeoutExpired:
                app.kill()
                app.wait()
        if driver and driver.poll() is None:
            driver.terminate()
            try:
                driver.wait(timeout=5)
            except subprocess.TimeoutExpired:
                driver.kill()
                driver.wait()
        if replay_thread:
            replay_thread.join(timeout=6)
        reader.join()
        app.stdout.close()

    input_csv = args.inputs or output / "driver-input.csv"
    frame_csv = args.frames or output / "driver-frames.csv"
    for path, explicit, frames in ((input_csv, args.inputs, False), (frame_csv, args.frames, True)):
        if path.exists():
            try:
                events.extend(list(read_events(path, frames=frames)))
            except (OSError, TypeError, ValueError) as error:
                driver_errors.append(str(error))
        elif explicit:
            driver_errors.append(f"missing trace file: {path}")
    finished = time.time_ns()
    start = events[0]["ns"]
    events = [event for event in events if start <= event["ns"] <= finished]
    events.sort(key=lambda event: event["ns"])
    with (output / "timeline.jsonl").open("w") as timeline:
        for event in events:
            timeline.write(json.dumps(event) + "\n")

    report = summarize(events, args.refresh_hz)
    if not args.test_dc and not any(event["event"] == "fixture_ready" for event in events):
        driver_errors.append("fixture startup was not observed")
    if not args.test_dc and not any(event["event"] == "input" for event in events):
        driver_errors.append("no replay inputs were captured")
    if report["perf_log_records_dropped"]:
        driver_errors.append("the performance log queue dropped records; correlation is incomplete")
    report.update(mode="test-dc" if args.test_dc else "fixture", refresh_hz=args.refresh_hz,
                  errors=driver_errors)
    if not report["presentation_samples"]:
        print("Compositor presentation samples unavailable.", file=sys.stderr)
    if driver_errors:
        print("\n".join(driver_errors), file=sys.stderr)
    (output / "summary.json").write_text(json.dumps(report, indent=2) + "\n")
    print(output / "summary.json", flush=True)
    return bool(driver_errors)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True, help="new output directory")
    parser.add_argument("--test-dc", action="store_true", help="use config.toml from the current directory")
    parser.add_argument("--driver", type=Path, help="executable for a custom desktop/input driver")
    parser.add_argument("--inputs", type=Path, help="CSV of input event timestamps for a manual run")
    parser.add_argument("--frames", type=Path, help="CSV of compositor presentation timestamps")
    parser.add_argument("--binary", type=Path, help="prebuilt release binary with native-perf enabled")
    parser.add_argument("--refresh-hz", type=float, default=60.0)
    parser.add_argument("--duration", type=float, help="maximum capture seconds (60 fixture, 3900 Test DC)")
    args = parser.parse_args()
    if args.duration is None:
        args.duration = 3900.0 if args.test_dc else 60.0
    if not all(math.isfinite(value) and value > 0 for value in (args.duration, args.refresh_hz)):
        parser.error("duration and refresh rate must be finite and positive")
    if not args.test_dc and args.inputs and not args.driver:
        parser.error("use --inputs with --driver or --test-dc")
    if not args.test_dc and not args.driver and (not os.environ.get("DISPLAY") or not shutil.which("xdotool")):
        parser.error("the built-in fixture driver needs DISPLAY and xdotool; otherwise use --driver")
    for name in ("out", "driver", "inputs", "frames", "binary"):
        path = getattr(args, name)
        if path is not None:
            setattr(args, name, path.resolve())
    try:
        args.out.mkdir()
        args.out.chmod(0o700)
        return run(args, args.out, Path.cwd())
    except (OSError, subprocess.SubprocessError) as error:
        print(error, file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
