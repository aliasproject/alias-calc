"""Times launches inside tests/frame/run's container: wall time from spawn
to the first "frame committed" trace line, and resident memory 1 s in. 10
launches per case, median and range. Cases: the baseline binary (from
before the title bar) and the binary under test."""

import os
import select
import shutil
import statistics
import subprocess
import sys
import time

RUNS = 10


def launch(cmd, env):
    start = time.monotonic()
    p = subprocess.Popen(cmd, env=env, stderr=subprocess.PIPE, text=True)
    first = None
    # A build that never draws must not hang the run: give up after 10 s.
    os.set_blocking(p.stderr.fileno(), False)
    buffered = ""
    while first is None and time.monotonic() - start < 10 and p.poll() is None:
        if not select.select([p.stderr], [], [], 0.5)[0]:
            continue
        buffered += p.stderr.read() or ""
        if "frame committed" in buffered:
            first = (time.monotonic() - start) * 1000
    time.sleep(1)
    rss = None
    if p.poll() is not None:
        return first, 0
    with open(f"/proc/{p.pid}/status") as f:
        for line in f:
            if line.startswith("VmRSS:"):
                rss = int(line.split()[1])
    p.kill()
    p.wait()
    return first, rss


def main():
    comp = sys.argv[1]
    os.makedirs("/tmp/base", exist_ok=True)
    shutil.copy("/w/baseline", "/tmp/base/alias-calc")
    env = dict(os.environ, ALIAS_CALC_TRACE="1")
    env.pop("ALIAS_CALC_A11Y", None)
    cases = [
        ("before", ["/tmp/base/alias-calc"]),
        ("after", ["/tmp/app/alias-calc"]),
    ]
    for name, cmd in cases:
        firsts, rsss = [], []
        for _ in range(RUNS):
            f, r = launch(cmd, env)
            firsts.append(f)
            rsss.append(r)
        ok = [f for f in firsts if f is not None]
        fmt = lambda v: f"{statistics.median(v):.1f} ({min(v):.1f}-{max(v):.1f})"
        print(
            f"bench {comp} | {name} | first frame ms {fmt(ok) if ok else 'none'}"
            f" [{len(ok)}/{RUNS}] | RSS KiB {statistics.median(rsss):.0f} ({min(rsss)}-{max(rsss)})"
        )


main()
