"""Times launches inside tests/frame/run's container: wall time from spawn
to the first "frame committed" trace line, and resident memory 1 s in. 10
launches per case, median and range. Cases: the baseline binary (from
before the title bar) and the binary under test."""

import os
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
    for line in p.stderr:
        if "frame committed" in line:
            first = (time.monotonic() - start) * 1000
            break
    time.sleep(1)
    rss = None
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
