#!/usr/bin/env python3
"""Measure a Linux release daemon offline with bubblewrap and a private fleet."""

import argparse
import json
import os
import re
import shutil
import signal
import subprocess
import tempfile
import time
from pathlib import Path


def sandbox(args, work):
    cmd = [
        "bwrap", "--unshare-all", "--as-pid-1", "--die-with-parent",
        "--ro-bind", "/usr", "/usr", "--ro-bind", "/lib", "/lib",
        "--ro-bind-try", "/lib64", "/lib64", "--ro-bind", "/etc", "/etc",
        "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp",
        "--bind", str(work), "/work", "--chdir", "/work",
        "--ro-bind", str(args.binary.resolve()), "/tg", "--clearenv",
        "--setenv", "HOME", "/home/bench", "--setenv", "PATH", "/empty",
    ]
    trees = [".claude/projects", ".codex/sessions", ".codex/archived_sessions", ".grok/sessions"]
    for tree in trees:
        root = args.home / tree
        if root.is_dir():
            cmd.extend(["--ro-bind", str(root.resolve()), f"/home/bench/{tree}"])
    return cmd


def measure(proc, pid, log, args):
    status = Path(f"/proc/{pid}/status")
    stat = status.with_name("stat")
    ticks = os.sysconf("SC_CLK_TCK")
    previous = 0
    fetched = re.compile(rb"\[fetch\] .*?costs=(\d+) .*?elapsed=(\S+)\n")
    print("cycle,peak_anon_mib,idle_anon_mib,rss_hwm_mib,cpu_s,fetch_time,costs")
    with os.fdopen(os.pidfd_open(pid), "rb", buffering=0) as process:
        for i in range(args.cycles):
            if i and args.force:
                signal.pidfd_send_signal(process.fileno(), 42)
            deadline = time.monotonic() + args.interval + 180
            peak = 0
            pending = b""
            while proc.poll() is None and time.monotonic() < deadline:
                sample = status.read_text()
                anon = int(re.search(r"RssAnon:\s+(\d+)", sample)[1])
                peak = max(peak, anon)
                pending += log.read()
                result = fetched.search(pending)
                if result:
                    break
                time.sleep(0.005)
            else:
                raise RuntimeError("Daemon exited or refresh timed out")
            time.sleep(0.25)
            sample = status.read_text()
            idle = int(re.search(r"RssAnon:\s+(\d+)", sample)[1])
            hwm = int(re.search(r"VmHWM:\s+(\d+)", sample)[1])
            cpu = sum(map(int, stat.read_text().split()[13:15])) / ticks
            costs, elapsed = result.groups()
            if not int(costs):
                raise RuntimeError("No current usage found in the selected transcript trees")
            print(
                f"{i + 1},{peak / 1024:.1f},{idle / 1024:.1f},{hwm / 1024:.1f},"
                f"{cpu - previous:.2f},{elapsed.decode()},{int(costs)}",
                flush=True,
            )
            previous = cpu


def run(args, work):
    state = work / "state"
    state.mkdir()
    (work / "fleet").mkdir()
    if args.prices:
        shutil.copyfile(args.prices, state / "tokengauge-prices.json")
    if not args.backfill:
        (state / "tokengauge-backfilled").write_text("cloud\n")
    (work / "config.toml").write_text(f'''cache_file = "/work/state/usage.json"
refresh_secs = {args.interval}
stagger_ms = 0
ccusage_enabled = true
cost_source = "native"
[providers]
claude = true
codex = true
grok = true
[notifications]
enabled = false
[update]
enabled = false
[sync]
enabled = true
transport = "dir"
[sync.dir]
path = "/work/fleet"
''')
    cmd = sandbox(args, work)
    tg = ["/tg", "--config", "/work/config.toml"]
    subprocess.run(
        cmd + tg + ["--sync-init"], check=True,
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    log = work / "daemon.log"
    read_fd, write_fd = os.pipe()
    with (
        os.fdopen(read_fd) as info,
        os.fdopen(write_fd, "wb") as writer,
        log.open("wb") as output,
    ):
        daemon = cmd + ["--info-fd", str(write_fd)] + tg + ["--daemon"]
        with subprocess.Popen(daemon, pass_fds=(write_fd,), stdout=output, stderr=output) as proc:
            writer.close()
            try:
                pid = json.load(info)["child-pid"]
                with log.open("rb") as reader:
                    measure(proc, pid, reader, args)
            finally:
                proc.kill()
    if not any((work / "fleet").rglob("*.tgsync")):
        raise RuntimeError("No fleet contribution published")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--home", type=Path, default=Path.home(), help="home with transcript trees")
    parser.add_argument("--prices", type=Path, help="copy this cached price table")
    parser.add_argument("--cycles", type=int, default=10)
    parser.add_argument("--interval", type=int, default=10, help="refresh interval in seconds")
    parser.add_argument("--force", action="store_true", help="signal each refresh after startup")
    parser.add_argument("--backfill", action="store_true", help="start with a full history scan")
    args = parser.parse_args()
    if args.cycles < 1 or args.interval < 10:
        parser.error("Use at least one cycle and a refresh interval of at least 10 seconds")
    with tempfile.TemporaryDirectory() as directory:
        run(args, Path(directory))
