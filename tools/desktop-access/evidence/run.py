"""Build and run the evidence map's replay without cargo. Synthetic frames only.

    python3 -I tools/desktop-access/evidence/run.py test    # unit and replay tests
    python3 -I tools/desktop-access/evidence/run.py bench   # metrics + 10 ms audio probe

The map, shapes, tiles and replay modules are std-only, so plain rustc builds
them in a temporary directory that is removed afterwards. No display, no
PipeWire, no accessibility bus, no Tesseract and no network.
"""

import json
import math
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
SRC = HERE.parents[2] / "crates/ghost-desktop-seat/src/evidence"
MODULES = ["tiles", "shapes", "map", "replay"]


def root(kind):
    mods = "\n".join(f'    #[path = "{SRC / m}.rs"] pub mod {m};' for m in MODULES)
    text = f"#![allow(dead_code)]\npub mod evidence {{\n{mods}\n"
    if kind == "test":
        text += f'    #[cfg(test)] #[path = "{SRC}/tests.rs"] mod tests;\n}}\n'
    else:
        text += f'}}\n#[path = "{HERE}/bench.rs"] mod bench;\nfn main() {{ bench::main() }}\n'
    return text


def build(kind, out):
    src = Path(out) / f"{kind}.rs"
    src.write_text(root(kind))
    exe = Path(out) / kind
    args = ["rustc", "--edition", "2024", "-C", "opt-level=3", "-o", str(exe), str(src)]
    if kind == "test":
        args.insert(1, "--test")
    env = {"PATH": os.environ["PATH"], "HOME": os.environ.get("HOME", "/tmp")}
    subprocess.run(args, check=True, env=env)
    return exe


def distribution(samples):
    s = sorted(samples)
    return [round(s[math.ceil(len(s) * q) - 1], 4) for q in (0.5, 0.95, 1.0)]


def probe(child, cap=150):
    # Service a synthetic 10 ms, 16 kHz PCM block on absolute deadlines,
    # as tools/desktop-access/vision/trial.py does.
    start = time.monotonic()
    late = []
    while (child.poll() is None) if child else len(late) < cap:
        target = start + (len(late) + 1) * 0.01
        time.sleep(max(0, target - time.monotonic()))
        sum(x * x for x in range(-80, 80))
        late.append((time.monotonic() - target) * 1000)
        if target - start > 120:
            child.kill()
            raise TimeoutError
    return dict(n=len(late), late_ms=distribution(late), missed=sum(v >= 10 for v in late))


def bench(exe, rounds):
    print(json.dumps({"idle_probe": probe(None)}), flush=True)
    for nice in (0, 10):
        cmd = [str(exe), str(rounds)]
        if nice:
            cmd = ["nice", "-n", str(nice), *cmd]
        with subprocess.Popen(cmd, stdout=subprocess.PIPE, text=True) as child:
            audio = probe(child)
            lines = [json.loads(line) for line in child.stdout.read().splitlines() if line]
        if child.returncode:
            raise RuntimeError(f"bench exited {child.returncode}")
        if nice == 0:
            for line in lines:
                print(json.dumps(line))
        summary = dict(lines[-1], **lines[0])
        print(json.dumps({"nice": nice, "audio_probe": audio, **summary}), flush=True)


def main():
    kind = sys.argv[1] if len(sys.argv) > 1 else "test"
    with tempfile.TemporaryDirectory(prefix="ghost-evidence-") as out:
        if kind == "test":
            exe = build("test", out)
            subprocess.run([str(exe), "--test-threads", "4"], check=True)
        elif kind == "bench":
            bench(build("bench", out), int(sys.argv[2]) if len(sys.argv) > 2 else 3)
        else:
            raise SystemExit("usage: run.py test|bench [rounds]")


if __name__ == "__main__":
    main()
