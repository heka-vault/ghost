#!/usr/bin/env python3
"""Run the desktop rig's scenarios split across several machines.

    fleet.py hosts                       check each configured host
    fleet.py image                       build the rig image on the build host
    fleet.py ship [HOST ...]             copy the image to hosts that lack it
    fleet.py prepare [--rev REV]         binaries, compositor prefix, speech; ship them
    fleet.py run [options] [SCENARIO ...]
    fleet.py score RUN_DIR               merge a run's shards again and score them
    fleet.py compare RUN_A RUN_B         step results of two scored runs side by side

The hosts live in a local file that is never committed
(``~/.config/ghost-rig/hosts.toml``; see hosts.example.toml). See README.md.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import datetime
import json
import os
import queue
import shlex
import subprocess
import sys
import threading
import time
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config")) / "ghost-rig/hosts.toml"
CONTAINER_OUT = "/rig/out"
TEST_NAME = "desktop::coordinator::e2e::spoken_requests_travel_the_whole_loop"
SRC_DIRS = ("compositor", "tools/desktop-access")
HELDOUT = "tools/desktop-access/day/scenarios/heldout"
PASSING = ("hands_free", "recovered")
# How long a host's 1-minute load average still reflects a shard of ours.
OWN_LOAD_SECONDS = 150
# Non-overlapping hyperthread split measured on a 6c/12t workstation (#279):
# physical cores 0-3 (logical 0-3,6-9) for builds, physical cores 4-5 (logical 4,5,10,11) for rig.
WORKSTATION_BUILD_CPUS = "0-3,6-9"
WORKSTATION_RIG_CPUS = "4,5,10,11"


def parse_cpuset(spec: str) -> set[int]:
    """Parse a Linux cpuset string like '0-3,6-9' or '4,5,10,11' into CPU indices."""
    cpus: set[int] = set()
    for part in spec.split(","):
        token = part.strip()
        if not token:
            continue
        if "-" in token:
            lo_s, hi_s = token.split("-", 1)
            lo, hi = int(lo_s), int(hi_s)
            if hi < lo:
                raise ValueError(f"invalid cpuset range {token!r}")
            cpus.update(range(lo, hi + 1))
        else:
            cpus.add(int(token))
    return cpus


def read_sibling_topology(cpu_root: Path = Path("/sys/devices/system/cpu")) -> dict[int, set[int]]:
    """Map each logical CPU to all logical CPUs sharing its physical core."""
    topo: dict[int, set[int]] = {}
    if not cpu_root.is_dir():
        return topo
    for entry in sorted(cpu_root.glob("cpu[0-9]*")):
        suffix = entry.name[3:]
        if not suffix.isdigit():
            continue
        cpu = int(suffix)
        sib_file = entry / "topology/thread_siblings_list"
        if sib_file.is_file():
            try:
                topo[cpu] = parse_cpuset(sib_file.read_text().strip())
            except (OSError, ValueError):
                topo[cpu] = {cpu}
        else:
            topo[cpu] = {cpu}
    return topo


def physical_core_overlap(
    build_cpus: str,
    rig_cpus: str,
    topology: dict[int, set[int]] | None = None,
) -> list[tuple[int, int]]:
    """Return sorted (build_cpu, rig_cpu) pairs sharing a physical core or logical CPU."""
    if not build_cpus.strip() or not rig_cpus.strip():
        return []
    b_set = parse_cpuset(build_cpus)
    r_set = parse_cpuset(rig_cpus)
    topo = read_sibling_topology() if topology is None else topology
    overlaps: set[tuple[int, int]] = set()
    for b in b_set:
        siblings = topo.get(b, {b})
        for r in r_set:
            if r == b or r in siblings:
                overlaps.add((b, r))
    return sorted(overlaps)


def workstation_isolation_warnings(
    cfg: Config, topology: dict[int, set[int]] | None = None
) -> list[str]:
    """Warn if local host rig cpuset shares physical cores (HT siblings) with build_cpus."""
    warnings: list[str] = []
    if not cfg.build_cpus:
        return warnings
    for h in cfg.hosts:
        if not h.local or not h.cpuset:
            continue
        overlaps = physical_core_overlap(cfg.build_cpus, h.cpuset, topology=topology)
        if overlaps:
            pairs = ", ".join(f"{b}<->{r}" for b, r in overlaps[:6])
            warnings.append(
                f"host {h.name!r} cpuset={h.cpuset!r} shares physical core(s) with "
                f"build_cpus={cfg.build_cpus!r} ({pairs}); for a 6c/12t workstation use "
                f"build_cpus={WORKSTATION_BUILD_CPUS!r} and cpuset={WORKSTATION_RIG_CPUS!r}"
            )
    return warnings


# --- configuration ---------------------------------------------------------


@dataclass
class Host:
    name: str
    ssh: str = ""  # empty: this machine
    root: str = "~/ghost-rig"
    cpuset: str = ""
    lock: str = ""
    max_load: float = 2.5
    busy_if: list[str] = field(default_factory=list)
    timing: bool = False
    render_node: str = "/dev/dri/renderD128"
    # No render node in the container: Mesa's llvmpipe only. SwayFX cannot start
    # so (it needs a DRM device); the plain Sway build (--base sway) can.
    software: bool = False
    # The render node is passed but Mesa renders in software (llvmpipe), as on
    # a machine whose only DRM device is the kernel's virtual vgem.
    llvmpipe: bool = False
    extra_docker: list[str] = field(default_factory=list)

    @property
    def local(self) -> bool:
        return not self.ssh


@dataclass
class Config:
    scratch: Path
    target: Path
    build_host: str
    image: str
    build_image: str
    build_cpus: str
    hosts: list[Host]

    def host(self, name: str) -> Host:
        for h in self.hosts:
            if h.name == name:
                return h
        raise SystemExit(f"fleet: no host named {name!r} in the host file")


def load_config(path: Path = CONFIG) -> Config:
    if not path.exists():
        raise SystemExit(f"fleet: no host file at {path}; copy {HERE / 'hosts.example.toml'}")
    raw = tomllib.loads(path.read_text())
    scratch = Path(raw.get("scratch", "/tmp/ghost-fleet-runs"))
    hosts = [Host(**h) for h in raw.get("host", [])]
    if not hosts:
        raise SystemExit(f"fleet: {path} names no [[host]]")
    for h in hosts:
        if h.local:
            h.root = str(scratch / "host")
    return Config(
        scratch=scratch,
        target=Path(raw.get("target", "/tmp/ghost-fleet-target")),
        build_host=raw.get("build_host", hosts[0].name),
        image=raw.get("image", "ghost-rig-base:dev"),
        build_image=raw.get("build_image", "ghost-rig-build:dev"),
        build_cpus=raw.get("build_cpus", ""),
        hosts=hosts,
    )


# --- shell -------------------------------------------------------------------


def sh(host: Host, script: str, *, stdin=None, check=True, timeout=None, capture=True):
    """Run a bash script on a host (here, or over ssh). Secrets go on stdin only."""
    if host.local:
        argv = ["bash", "-c", script]
    else:
        argv = ["ssh", "-o", "BatchMode=yes", host.ssh, script]
    return subprocess.run(
        argv, input=stdin, text=True, capture_output=capture, check=check, timeout=timeout
    )


def root_of(host: Host) -> str:
    """The host's folder, as its shell expands it."""
    if host.root.startswith("~"):
        return host.root.replace("~", "$HOME", 1)
    return host.root


def rsync_to(host: Host, local: Path, remote_rel: str):
    if host.local:
        dest = Path(host.root) / remote_rel
        dest.mkdir(parents=True, exist_ok=True)
        subprocess.run(["rsync", "-a", "--delete", f"{local}/", f"{dest}/"], check=True)
        return
    sh(host, f'mkdir -p "{root_of(host)}/{remote_rel}"')
    remote = f"{host.ssh}:{host.root}/{remote_rel}/"
    ssh = "ssh -o BatchMode=yes"
    subprocess.run(["rsync", "-a", "--delete", "-e", ssh, f"{local}/", remote], check=True)


def rsync_from(host: Host, remote_rel: str, local: Path):
    local.mkdir(parents=True, exist_ok=True)
    if host.local:
        subprocess.run(["rsync", "-a", f"{Path(host.root) / remote_rel}/", f"{local}/"], check=True)
        return
    remote = f"{host.ssh}:{host.root}/{remote_rel}/"
    subprocess.run(["rsync", "-a", "-e", "ssh -o BatchMode=yes", remote, f"{local}/"], check=True)


def log(msg: str):
    stamp = datetime.datetime.now().strftime("%H:%M:%S")
    print(f"fleet {stamp} {msg}", flush=True)


# --- hosts -------------------------------------------------------------------


@dataclass
class Probe:
    ok: bool
    busy: str = ""
    load: float = 0.0
    cores: int = 0
    mem_gb: float = 0.0
    image: str = ""
    render_gid: str = ""
    error: str = ""


def probe(host: Host, image: str) -> Probe:
    busy = " ".join(shlex.quote(p) for p in host.busy_if)
    script = f"""
set -u
read l1 _ < /proc/loadavg
echo "load=$l1"
echo "cores=$(nproc)"
echo "mem=$(awk '/MemTotal/ {{print $2}}' /proc/meminfo)"
# The layers' content digests: the same across Docker's two image stores,
# which report different image ids for one image.
echo "image=$(docker image inspect --format '{{{{json .RootFS.Layers}}}}' {shlex.quote(image)} \\
    2>/dev/null | sha256sum | cut -c1-64)"
docker image inspect {shlex.quote(image)} >/dev/null 2>&1 || echo "noimage=1"
echo "gid=$(stat -c %g {shlex.quote(host.render_node)} 2>/dev/null)"
# This shell's own command line holds the patterns: leave it out.
for p in {busy}; do pgrep -f -- "$p" | grep -qvx "$$" && echo "busy=$p"; done
true
"""
    try:
        out = sh(host, script, timeout=30).stdout
    except (subprocess.SubprocessError, OSError) as e:
        return Probe(ok=False, error=(str(e).splitlines() or ["?"])[0][:200])
    kv: dict[str, str] = {}
    for line in out.splitlines():
        if "=" in line:
            k, v = line.split("=", 1)
            kv.setdefault(k, v)
    p = Probe(
        ok=True,
        load=float(kv.get("load", 0) or 0),
        cores=int(kv.get("cores", 0) or 0),
        mem_gb=round(int(kv.get("mem", 0) or 0) / 1024 / 1024, 1),
        image="" if kv.get("noimage") else kv.get("image", ""),
        render_gid=kv.get("gid", ""),
    )
    p.busy = busy_reason(host, p.load, kv.get("busy", ""))
    return p


def render_mode(host: Host) -> str:
    if host.software:
        return "no render node, llvmpipe"
    return "render node, llvmpipe" if host.llvmpipe else "render node, GPU"


def busy_reason(host: Host, load: float, process: str) -> str:
    if process:
        return f"running {process}"
    if load > host.max_load:
        return f"load {load} over {host.max_load}"
    return ""


def cmd_hosts(cfg: Config, _args):
    for w in workstation_isolation_warnings(cfg):
        print(f"fleet warning: {w}", file=sys.stderr)
    for h in cfg.hosts:
        p = probe(h, cfg.image)
        if not p.ok:
            print(f"{h.name:16} unreachable: {p.error}")
            continue
        state = p.busy or "idle"
        img = p.image[:12] if p.image else "missing"
        if h.software:
            gpu = "software rendering"
        else:
            gpu = f"render gid {p.render_gid}" if p.render_gid else "NO render node"
        print(
            f"{h.name:16} {p.cores} cores {p.mem_gb} GB load {p.load:<5} {state:24} "
            f"image {img} {gpu}"
        )


# --- the image -----------------------------------------------------------------

CHROME = "google-chrome-stable_158.0.8127.107-1_amd64.deb"
CHROME_SHA = "fad824640cf22c30d0107952e4fa725da307e249e3401ffce67106e9229d6c78"
ELECTRON = "electron-v44.4.2-linux-x64.zip"
ELECTRON_SHA = "ad71063e77da29a647f872b090478f9fa9ccffd67de7b2ae6315409cf1f13436"


def cmd_image(cfg: Config, args):
    """Stage the context on the build host and build both images there."""
    host = cfg.host(args.on or cfg.build_host)
    cache = Path(os.environ.get("GHOST_CACHE_DIR", Path.home() / ".cache/ghost"))
    ctx = cfg.scratch / "image-context"
    ctx.mkdir(parents=True, exist_ok=True)
    (ctx / "Dockerfile").write_bytes((HERE / "Dockerfile").read_bytes())
    (ctx / "packages").write_bytes((REPO / "compositor/install/packages").read_bytes())
    log(f"staging the image context on {host.name}")
    rsync_to(host, ctx, "context-meta")
    # The speech models as the native run has them, byte for byte.
    for sub in ("models", "kokoro", "onnxruntime"):
        rsync_to(host, cache / sub, f"context/cache/{sub}")
    electron = sorted(Path.home().glob(f".cache/electron/*/{ELECTRON}"))
    if not electron:
        raise SystemExit("fleet: no cached Electron 44.4.2 zip")
    single = cfg.scratch / "image-single"
    (single / "desktop").mkdir(parents=True, exist_ok=True)
    subprocess.run(
        ["cp", str(cache / "desktop/dracula-gtk.tar.gz"), str(single / "desktop/")], check=True
    )
    subprocess.run(["cp", str(electron[0]), str(single)], check=True)
    rsync_to(host, single, "context-single")
    r = root_of(host)
    script = f"""
set -euo pipefail
cd "{r}/context"
cp ../context-meta/Dockerfile ../context-meta/packages .
mkdir -p cache/desktop
cp ../context-single/desktop/dracula-gtk.tar.gz cache/desktop/
cp ../context-single/{ELECTRON} .
[[ -f google-chrome-stable.deb ]] || curl -fsSLo google-chrome-stable.deb \\
    https://dl.google.com/linux/chrome/deb/pool/main/g/google-chrome-stable/{CHROME}
echo "{CHROME_SHA}  google-chrome-stable.deb" | sha256sum -c --quiet
echo "{ELECTRON_SHA}  {ELECTRON}" | sha256sum -c --quiet
docker build -q --target base -t {shlex.quote(cfg.image)} .
docker build -q --target build -t {shlex.quote(cfg.build_image)} .
"""
    log(f"building {cfg.image} and {cfg.build_image} on {host.name}")
    t0 = time.monotonic()
    sh(host, script, capture=False)
    log(f"built in {time.monotonic() - t0:.0f} s")


def cmd_ship(cfg: Config, args):
    src = cfg.host(args.source or cfg.build_host)
    sp = probe(src, cfg.image)
    if not sp.image:
        raise SystemExit(f"fleet: {cfg.image} is not on {src.name}")
    targets = [cfg.host(n) for n in args.hosts] if args.hosts else cfg.hosts
    for h in targets:
        if h is src:
            continue
        p = probe(h, cfg.image)
        if p.image == sp.image:
            log(f"{h.name} has {cfg.image}")
            continue
        log(f"shipping {cfg.image} to {h.name}")
        t0 = time.monotonic()
        save = ["docker", "save", cfg.image]
        if not src.local:
            save = ["ssh", "-o", "BatchMode=yes", src.ssh, shlex.join(save)]
        load = ["docker", "load", "-q"]
        if not h.local:
            load = ["ssh", "-o", "BatchMode=yes", h.ssh, shlex.join(load)]
        with subprocess.Popen(save, stdout=subprocess.PIPE) as s:
            subprocess.run(load, stdin=s.stdout, check=True, stdout=subprocess.DEVNULL)
        log(f"{h.name}: {time.monotonic() - t0:.0f} s")


# --- the payload -----------------------------------------------------------------


def git(*args: str, cwd: Path = REPO) -> str:
    out = subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True)
    return out.stdout.strip()


def snapshot(cfg: Config, rev: str) -> Path:
    """A detached worktree at a fixed path: the test binary's compiled repository path."""
    src = cfg.scratch / "src"
    commit = git("rev-parse", f"{rev}^{{commit}}")
    if not src.exists():
        git("worktree", "add", "-q", "--detach", str(src), commit)
    else:
        git("checkout", "-q", "--detach", commit, cwd=src)
    return src


def test_executable(cargo_json: str) -> Path | None:
    test = None
    for line in cargo_json.splitlines():
        m = json.loads(line)
        if (
            m.get("reason") == "compiler-artifact"
            and m["target"]["name"] == "ghostd"
            and m["profile"]["test"]
            and m.get("executable")
        ):
            test = Path(m["executable"])
    return test


def build_binaries(cfg: Config, src: Path) -> tuple[Path, Path]:
    env = dict(
        os.environ,
        CARGO_TARGET_DIR=str(cfg.target),
        CARGO_INCREMENTAL="0",
        CARGO_PROFILE_TEST_DEBUG="0",
    )
    pin = ["taskset", "-c", cfg.build_cpus] if cfg.build_cpus else []
    log("building ghostd and the e2e test binary (release)")
    cargo = [*pin, "cargo"]
    subprocess.run(
        [*cargo, "build", "-q", "-p", "ghostd", "--bin", "ghostd", "--release"],
        cwd=src,
        env=env,
        check=True,
    )
    out = subprocess.run(
        [*cargo, "test", "-q", "-p", "ghostd", "--lib", "--release", "--no-run"]
        + ["--message-format=json"],
        cwd=src,
        env=env,
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    test = test_executable(out)
    if test is None:
        raise SystemExit("fleet: cargo named no test binary")
    return cfg.target / "release/ghostd", test


def payload_dir(cfg: Config, commit: str) -> Path:
    return cfg.scratch / "payload" / commit


def build_payload(cfg: Config, rev: str) -> dict:
    src = snapshot(cfg, rev)
    commit = git("rev-parse", "HEAD", cwd=src)
    fx = git("rev-parse", "HEAD:compositor", cwd=src)[:12]
    pay = payload_dir(cfg, commit)
    if (pay / "meta.json").exists():
        # A commit's payload never changes: built once, shipped as it is.
        return json.loads((pay / "meta.json").read_text())
    ghostd, test = build_binaries(cfg, src)
    (pay / "bin").mkdir(parents=True, exist_ok=True)
    # Debug sections only are dropped (a tenth of the size to ship); the code
    # that runs is the native build's, byte for byte.
    for built, name in ((ghostd, "ghostd"), (test, "ghostd-test")):
        subprocess.run(
            ["objcopy", "--strip-debug", str(built), str(pay / "bin" / name)], check=True
        )
    # The repository's tools at that commit, never the held-out scenarios.
    tree = pay / "src"
    subprocess.run(["rm", "-rf", str(tree)], check=True)
    tree.mkdir()
    archive = subprocess.run(
        ["git", "archive", "--format=tar", "HEAD", "--", *SRC_DIRS, f":!{HELDOUT}"],
        cwd=src,
        check=True,
        capture_output=True,
    ).stdout
    subprocess.run(["tar", "-x", "-C", str(tree)], input=archive, check=True)
    # The test binary finds the repository as CARGO_MANIFEST_DIR/../.., so the
    # crate's folder must exist for the path to resolve.
    (tree / "crates/ghostd").mkdir(parents=True)
    meta = dict(commit=commit, src_path=str(src), fx=fx)
    (pay / "meta.json").write_text(json.dumps(meta, indent=1) + "\n")
    return meta


def prefix_name(meta: dict, base: str) -> str:
    """A prefix folder per compositor tree and base (swayfx, or sway with pixman)."""
    return meta["fx"] if base == "swayfx" else f"{meta['fx']}-{base}"


def build_prefix(cfg: Config, meta: dict, base: str = "swayfx"):
    """The compositor prefix for this compositor tree, built in the build image."""
    fx = prefix_name(meta, base)
    local = cfg.scratch / "fx" / fx
    if (local / "bin/sway").exists():
        return
    host = cfg.host(cfg.build_host)
    pay = payload_dir(cfg, meta["commit"])
    rsync_to(host, pay / "src/compositor", f"fxsrc/{meta['fx']}/compositor")
    r = root_of(host)
    image = shlex.quote(cfg.build_image)
    script = f"""
set -euo pipefail
rm -rf "{r}/fx/{fx}"
mkdir -p "{r}/fx/{fx}"
docker run --rm --user "$(id -u):$(id -g)" -e JOBS="$(nproc)" -e HOME=/tmp \\
    -e GHOST_BASE={shlex.quote(base)} \\
    -v "{r}/fxsrc/{meta["fx"]}":/rig/src:ro -v "{r}/fx/{fx}":/rig/fx \\
    -w /rig/src {image} compositor/build /rig/fx --lab
cd "{r}/fx/{fx}"
ln -sfn /usr usr
ln -sfn /rig/electron electron
"""
    log(f"building the compositor prefix {fx} on {host.name}")
    t0 = time.monotonic()
    sh(host, script, capture=False)
    log(f"compositor prefix built in {time.monotonic() - t0:.0f} s")
    rsync_from(host, f"fx/{fx}", local)


def speech_lines(plan: list[dict]) -> list[str]:
    said = set()
    for s in plan:
        for st in s["steps"]:
            said.update(w.strip() for w in (*st["say"], *st["recover"]) if w.strip())
    return sorted(said)


def render_speech(cfg: Config, meta: dict, plan: list[dict]):
    """Every line the plan can say, rendered natively once into the shared cache."""
    lines = speech_lines(plan)
    utt = cfg.scratch / "utterances"
    utt.mkdir(parents=True, exist_ok=True)
    listing = cfg.scratch / "utterances.txt"
    listing.write_text("\n".join(lines) + "\n")
    pay = payload_dir(cfg, meta["commit"])
    cache = os.environ.get("GHOST_CACHE_DIR", str(Path.home() / ".cache/ghost"))
    ort = f"{cache}/onnxruntime/1.24.4/lib/libonnxruntime.so.1.24.4"
    env = dict(
        os.environ,
        GHOST_E2E_RENDER=str(listing),
        GHOST_E2E_UTTERANCES=str(utt),
        GHOST_CACHE_DIR=cache,
        ORT_DYLIB_PATH=os.environ.get("ORT_DYLIB_PATH", ort),
    )
    pin = ["taskset", "-c", cfg.build_cpus] if cfg.build_cpus else []
    log(f"rendering {len(lines)} lines of speech")
    test = [str(pay / "bin/ghostd-test"), TEST_NAME, "--exact", "--ignored", "--nocapture"]
    subprocess.run([*pin, *test, "--test-threads=1"], env=env, check=True, capture_output=True)


def plan_for(src: Path, names: list[str], out: Path) -> list[dict]:
    argv = [sys.executable, "-B", str(src / "tools/desktop-access/e2e/score.py"), "plan", str(out)]
    for n in names:
        argv += ["--scenario", n]
    subprocess.run(argv, cwd=src, check=True, capture_output=True)
    return json.loads(out.read_text())


def cmd_prepare(cfg: Config, args):
    meta = build_payload(cfg, args.rev)
    log(f"payload {meta['commit'][:10]}, compositor tree {meta['fx']}")
    for base in args.base:
        build_prefix(cfg, meta, base)
    plan = plan_for(cfg.scratch / "src", [], cfg.scratch / "plan-all.json")
    render_speech(cfg, meta, plan)
    hosts = [h for h in cfg.hosts if not args.hosts or h.name in args.hosts]
    ship_payload(cfg, meta, hosts, [prefix_name(meta, b) for b in args.base])


def ship_payload(cfg: Config, meta: dict, hosts: list[Host], prefixes: list[str]):
    pay = payload_dir(cfg, meta["commit"])
    for h in hosts:
        t0 = time.monotonic()
        rsync_to(h, pay, f"payload/{meta['commit']}")
        for fx in prefixes:
            rsync_to(h, cfg.scratch / "fx" / fx, f"fx/{fx}")
        rsync_to(h, cfg.scratch / "utterances", "utterances")
        log(f"payload on {h.name} in {time.monotonic() - t0:.0f} s")


# --- running ---------------------------------------------------------------------


@dataclass
class Job:
    rep: int
    scenario: str
    weight: int
    attempts: list[str] = field(default_factory=list)


def chunks_of(jobs: list[Job], size: int) -> list[list[Job]]:
    """Heaviest first; a chunk never holds the same scenario twice."""
    pending = sorted(jobs, key=lambda j: (-j.weight, j.scenario, j.rep))
    out: list[list[Job]] = []
    while pending:
        chunk: list[Job] = []
        names: set[str] = set()
        rest = []
        for j in pending:
            if len(chunk) < size and j.scenario not in names:
                chunk.append(j)
                names.add(j.scenario)
            else:
                rest.append(j)
        out.append(chunk)
        pending = rest
    return out


def docker_command(
    cfg: Config,
    host: Host,
    meta: dict,
    out_rel: str,
    name: str,
    gid: str,
    live: bool,
    scenarios: list[str],
) -> str:
    """The shell command that runs one shard's container on its host."""
    r = root_of(host)
    pay = f"{r}/payload/{meta['commit']}"
    src = meta["src_path"]
    parts = ["docker", "run", "--rm", "-i", "--init", "--name", name]
    parts += ["--user", '"$(id -u):$(id -g)"', "--shm-size", "2g"]
    parts += ["-e", f"GHOST_E2E_COMMIT={meta['commit']}", "-e", f"GHOST_FLEET_SRC={src}"]
    parts += ["-v", f'"{pay}/src":{src}:ro', "-v", f'"{pay}/bin":/rig/payload/bin:ro']
    parts += ["-v", f'"{r}/utterances":/rig/payload/utterances:ro']
    parts += ["-v", f'"{r}/fx/{meta["fx"]}":/rig/fx:ro', "-v", f'"{r}/{out_rel}":{CONTAINER_OUT}']
    if host.software or host.llvmpipe:
        parts += ["-e", "LIBGL_ALWAYS_SOFTWARE=1", "-e", "GALLIUM_DRIVER=llvmpipe"]
    if not host.software:
        parts += ["--device", host.render_node, "--group-add", gid or "render"]
    if host.cpuset:
        parts += ["--cpuset-cpus", host.cpuset]
    if not live:
        parts += ["--network", "none"]
    parts += host.extra_docker
    parts += [shlex.quote(cfg.image), f"{src}/tools/desktop-access/e2e/fleet/inside.sh"]
    parts += [shlex.quote(s) for s in scenarios]
    cmd = " ".join(parts)
    if host.lock:
        # The workstation's rule: one desktop session at a time.
        cmd = f"flock {shlex.quote(host.lock)} {cmd}"
    return cmd


@dataclass
class Shard:
    id: str
    host: str
    jobs: list[Job]
    seconds: float = 0.0
    status: str = ""
    recorded: list[str] = field(default_factory=list)
    memory_gb: float | None = None


def memory_peak(log_text: str) -> float | None:
    """The container's peak memory in GB, as inside.sh reports it."""
    for line in reversed(log_text.splitlines()):
        if line.startswith("fleet: memory.peak "):
            value = line.split()[-1]
            return round(int(value) / 1e9, 2) if value.isdigit() else None
    return None


def recorded_scenarios(shard_dir: Path) -> set[str]:
    seen = set()
    for steps in shard_dir.glob("2*/steps.jsonl"):
        for line in steps.read_text().splitlines():
            if line.strip():
                name = json.loads(line).get("scenario")
                if name:
                    seen.add(name)
    return seen


class Runner:
    """Hosts pull chunks of scenarios from one queue; failures move elsewhere."""

    def __init__(self, cfg, meta, run_dir, hosts, *, key, chunk, timeout, busy_wait, seq=0):
        self.cfg, self.meta, self.run_dir = cfg, meta, run_dir
        self.hosts: list[Host] = list(hosts)
        self.key = key
        self.chunk, self.timeout, self.busy_wait = chunk, timeout, busy_wait
        self.queue: queue.Queue[list[Job]] = queue.Queue()
        self.lock = threading.Lock()
        self.shards: list[Shard] = []
        self.events: list[dict] = []
        self.failed_jobs: list[Job] = []
        self.outstanding = 0
        self.seq = seq
        self.on_shard = lambda: None

    def event(self, host: str, kind: str, detail: str = ""):
        with self.lock:
            self.events.append(dict(t=round(time.time(), 1), host=host, kind=kind, detail=detail))
        log(f"{host}: {kind} {detail}".rstrip())

    def submit(self, chunk: list[Job]):
        with self.lock:
            self.outstanding += 1
        self.queue.put(chunk)

    def settle(self):
        with self.lock:
            self.outstanding -= 1

    def finished(self) -> bool:
        with self.lock:
            return self.outstanding <= 0 or not self.hosts

    def alive(self) -> set[str]:
        with self.lock:
            return {h.name for h in self.hosts}

    def requeue(self, jobs: list[Job], host: str):
        """Scenarios a failed shard did not record go to another host, once."""
        others = self.alive() - {host}
        for j in jobs:
            j.attempts.append(host)
            if len(j.attempts) >= 2 or not others:
                with self.lock:
                    self.failed_jobs.append(j)
                self.event(host, "gave up", f"{j.scenario} (repeat {j.rep})")
            else:
                self.submit([j])

    def drop_host(self, host: Host):
        with self.lock:
            self.hosts = [h for h in self.hosts if h is not host]

    def worker(self, host: Host):
        own_until = 0.0
        while not self.finished():
            try:
                chunk = self.queue.get(timeout=2)
            except queue.Empty:
                continue
            if any(host.name in j.attempts for j in chunk) and len(self.alive()) > 1:
                self.queue.put(chunk)
                time.sleep(2)
                continue
            p = probe(host, self.cfg.image)
            if not p.ok or not p.image:
                self.queue.put(chunk)
                self.event(host.name, "unfit", p.error or f"no {self.cfg.image}")
                self.drop_host(host)
                return
            if p.busy.startswith("load") and time.monotonic() < own_until:
                # The load average still counts our own session that just ended.
                p.busy = ""
            if p.busy and not host.lock:
                self.queue.put(chunk)
                self.event(host.name, "busy", p.busy)
                time.sleep(self.busy_wait)
                continue
            self.run_shard(host, chunk, p.render_gid)
            own_until = time.monotonic() + OWN_LOAD_SECONDS
            self.settle()
        # Whatever is left when the last host is gone is reported, not lost.
        while not self.hosts:
            try:
                chunk = self.queue.get_nowait()
            except queue.Empty:
                break
            with self.lock:
                self.failed_jobs.extend(chunk)
                self.outstanding -= 1

    def run_shard(self, host: Host, chunk: list[Job], gid: str):
        with self.lock:
            self.seq += 1
            sid = f"{self.seq:03d}-{host.name}"
        shard = Shard(id=sid, host=host.name, jobs=chunk)
        out_rel = f"out/{self.run_dir.name}/{sid}"
        name = f"ghost-rig-{self.run_dir.name.lower()}-{self.seq:03d}"
        scen = [j.scenario for j in chunk]
        cmd = f'mkdir -p "{root_of(host)}/{out_rel}" && ' + docker_command(
            self.cfg, host, self.meta, out_rel, name, gid, bool(self.key), scen
        )
        self.event(host.name, "start", f"{sid}: {' '.join(scen)}")
        t0 = time.monotonic()
        tail = ""
        try:
            r = sh(host, cmd, stdin=(self.key or "") + "\n", check=False, timeout=self.timeout)
            shard.status = f"exit {r.returncode}"
            tail = (r.stdout + r.stderr)[-200000:]
        except subprocess.TimeoutExpired:
            sh(host, f"docker rm -f {name} >/dev/null 2>&1 || true", check=False, timeout=60)
            shard.status = "timeout"
        shard.seconds = round(time.monotonic() - t0, 1)
        local = self.run_dir / "shards" / sid
        try:
            rsync_from(host, out_rel, local)
        except subprocess.CalledProcessError:
            shard.status += ", nothing collected"
        local.mkdir(parents=True, exist_ok=True)
        (local / "shard.log").write_text(tail)
        recorded = recorded_scenarios(local)
        shard.recorded = sorted(recorded)
        shard.memory_gb = memory_peak(tail)
        with self.lock:
            self.shards.append(shard)
        self.on_shard()
        missing = [j for j in chunk if j.scenario not in recorded]
        self.event(
            host.name,
            "end",
            f"{sid} {shard.status} in {shard.seconds} s, "
            f"{len(chunk) - len(missing)}/{len(chunk)} recorded",
        )
        if missing:
            if not recorded:
                self.event(host.name, "dropped", "a shard recorded nothing")
                self.drop_host(host)
            self.requeue(missing, host.name)


def fetch_key() -> str:
    """TYPESAFE_API_KEY from the vault, into this process's memory only."""
    env_file = Path.home() / ".config/heka-vault/heka-ops.env"
    script = (
        f"set -a; . {shlex.quote(str(env_file))}; set +a; "
        'curl -fsS -H "Authorization: Bearer $HEKA_VAULT_TOKEN" '
        '"$HEKA_VAULT_URL/api/v1/projects/${HEKA_VAULT_PROJECT:-heka-ops}/secrets/'
        'TYPESAFE_API_KEY?env=dev&format=raw"'
    )
    out = subprocess.run(["bash", "-c", script], check=True, capture_output=True, text=True)
    key = out.stdout.strip()
    if not key or "\n" in key:
        raise SystemExit("fleet: the vault gave no single-line key")
    return key


def cmd_run(cfg: Config, args):
    for w in workstation_isolation_warnings(cfg):
        log(f"warning: {w}")
    commit = git("rev-parse", "HEAD", cwd=cfg.scratch / "src")
    meta = json.loads((payload_dir(cfg, commit) / "meta.json").read_text())
    meta = dict(meta, fx=prefix_name(meta, args.base))
    hosts = [cfg.host(n) for n in args.hosts] if args.hosts else list(cfg.hosts)
    run = datetime.datetime.now(datetime.UTC).strftime("%Y%m%dT%H%M%SZ")
    run_dir = cfg.scratch / "runs" / run
    run_dir.mkdir(parents=True)
    plan = plan_for(cfg.scratch / "src", args.scenarios, run_dir / "plan.json")
    known = {s["name"] for s in plan}
    if args.scenarios and set(args.scenarios) - known:
        raise SystemExit(f"fleet: unknown scenarios {sorted(set(args.scenarios) - known)}")
    key = fetch_key() if args.live else ""
    weight = {s["name"]: max(1, len(s["steps"])) for s in plan}
    reps = range(1, args.repeat + 1)
    jobs = [Job(rep, s["name"], weight[s["name"]]) for rep in reps for s in plan]
    opts = dict(key=key, chunk=args.chunk, timeout=args.timeout, busy_wait=args.busy_wait)
    del key
    if args.each_host:
        runners = []
        for i, h in enumerate(hosts):
            r = Runner(cfg, meta, run_dir, [h], seq=i * 100, **opts)
            for c in chunks_of([Job(j.rep, j.scenario, j.weight) for j in jobs], args.chunk):
                r.submit(c)
            runners.append((r, h))
    else:
        r = Runner(cfg, meta, run_dir, hosts, **opts)
        for c in chunks_of(jobs, args.chunk):
            r.submit(c)
        runners = [(r, h) for h in hosts]
    unique = list({id(r): r for r, _ in runners}.values())
    t0 = time.monotonic()
    save_lock = threading.Lock()

    def save(done: bool):
        """fleet.json after every shard, so a run cut short can still be scored."""
        with save_lock:
            record = dict(
                run=run,
                commit=commit,
                mode="each" if args.each_host else "split",
                base=args.base,
                render={h.name: render_mode(h) for h in hosts},
                live=bool(args.live),
                repeat=args.repeat,
                chunk=args.chunk,
                wall_seconds=round(time.monotonic() - t0, 1),
                finished=done,
                hosts=[h.name for h in hosts],
                shards=[
                    dict(
                        id=s.id,
                        host=s.host,
                        seconds=s.seconds,
                        status=s.status,
                        memory_gb=s.memory_gb,
                        jobs=[[j.rep, j.scenario] for j in s.jobs],
                        recorded=s.recorded,
                    )
                    for r in unique
                    for s in list(r.shards)
                ],
                events=[e for r in unique for e in list(r.events)],
                failed=[[j.rep, j.scenario, j.attempts] for r in unique for j in r.failed_jobs],
            )
            tmp = run_dir / "fleet.json.part"
            tmp.write_text(json.dumps(record, indent=1) + "\n")
            tmp.replace(run_dir / "fleet.json")

    for r in unique:
        r.on_shard = lambda: save(False)
    with concurrent.futures.ThreadPoolExecutor(len(runners)) as pool:
        for f in [pool.submit(r.worker, h) for r, h in runners]:
            f.result()
    save(True)
    for r in unique:
        for h in r.hosts or hosts:
            sh(h, f'rm -rf "{root_of(h)}/out/{run}"', check=False, timeout=60)
    print(score_run(cfg, run_dir))


# --- merging and scoring ------------------------------------------------------------


def localize(line: str, shard_dir: Path) -> str:
    """A record's container paths (frames, screenshots) as paths on this machine."""
    return line.replace(f'"{CONTAINER_OUT}/', f'"{shard_dir}/')


def shard_records(run_dir: Path, fleet: dict) -> list[tuple[str, int, dict]]:
    """(host, repeat, record) for every recorded step."""
    rep_of = {}
    for s in fleet["shards"]:
        for rep, name in s["jobs"]:
            rep_of[(s["id"], name)] = rep
    host_of = {s["id"]: s["host"] for s in fleet["shards"]}
    out = []
    for sid in sorted(host_of):
        local = run_dir / "shards" / sid
        for steps in sorted(local.glob("2*/steps.jsonl")):
            for line in steps.read_text().splitlines():
                if not line.strip():
                    continue
                rec = json.loads(localize(line, local))
                rep = rep_of.get((sid, rec.get("scenario")))
                if rep is not None:
                    out.append((host_of[sid], rep, rec))
    return out


def write_merged(dest: Path, records: list[dict], plan: list[dict], meta: dict):
    order = {s["name"]: i for i, s in enumerate(plan)}
    records = sorted(
        records, key=lambda r: (order.get(r.get("scenario"), 1 << 30), r.get("index", 0))
    )
    dest.mkdir(parents=True, exist_ok=True)
    (dest / "steps.jsonl").write_text("".join(json.dumps(r) + "\n" for r in records))
    (dest / "run.json").write_text(json.dumps(meta) + "\n")
    (dest / "plan.json").write_text(json.dumps(plan) + "\n")


def score_dir(src: Path, d: Path, commit: str) -> dict:
    score = str(src / "tools/desktop-access/e2e/score.py")
    argv = [sys.executable, "-B", score, "build", str(d), "--commit", commit]
    argv += ["--ledger", str(d / "ledger"), "--card", str(d / "scorecard.md")]
    subprocess.run(argv, cwd=src, check=True, capture_output=True)
    return json.loads((d / "scorecard.json").read_text())


def latency(card: dict, label: str) -> dict:
    v = (card.get("latency_ms") or {}).get(label) or {}
    return dict(n=v.get("n", 0), median=v.get("median"), p95=v.get("p95"))


def headline(card: dict) -> dict:
    tasks = (card.get("tasks") or {}).get("all") or {}
    steps = card.get("steps") or []
    return dict(
        tasks_completed=tasks.get("completed", 0),
        tasks_total=tasks.get("total", 0),
        steps_passed=sum(1 for s in steps if s.get("outcome") in PASSING),
        steps_total=len(steps),
        wrong=(card.get("totals") or {}).get("wrong", 0),
        first_feedback=latency(card, "last syllable to first feedback"),
        verified=latency(card, "last syllable to effect verified"),
        first_progress=latency(card, "last syllable to first visible progress"),
    )


def step_outcomes(card: dict) -> dict[tuple[str, int], str]:
    return {(s["scenario"], s["index"]): s["outcome"] for s in card.get("steps") or []}


def task_status(card: dict) -> dict[str, bool]:
    """A task completes when every step passed hands-free (day.py's rule)."""
    by: dict[str, list[str]] = {}
    for s in card.get("steps") or []:
        by.setdefault(s["scenario"], []).append(s["outcome"])
    return {k: all(o == "hands_free" for o in v) for k, v in by.items()}


def pass_rates(cards: list[dict]) -> tuple[dict[str, float], dict[tuple[str, int], float]]:
    """Per scenario (whole task completed) and per step (passed), across sets."""
    tasks: dict[str, list[bool]] = {}
    steps: dict[tuple[str, int], list[bool]] = {}
    for card in cards:
        for k, v in task_status(card).items():
            tasks.setdefault(k, []).append(v)
        for k, o in step_outcomes(card).items():
            steps.setdefault(k, []).append(o in PASSING)

    def rate(v: list[bool]) -> float:
        return sum(v) / len(v)

    return {k: rate(v) for k, v in tasks.items()}, {k: rate(v) for k, v in steps.items()}


def fmt_ms(v: dict) -> str:
    if not v or not v.get("n"):
        return "n/a"
    return f"{v['median']:.0f} / {v['p95']:.0f} (n={v['n']})"


def group_key(mode: str, host: str, rep: int) -> str:
    return f"{host}/rep-{rep}" if mode == "each" else f"rep-{rep}"


def score_run(cfg: Config, run_dir: Path) -> str:
    fleet = json.loads((run_dir / "fleet.json").read_text())
    plan = json.loads((run_dir / "plan.json").read_text())
    src = cfg.scratch / "src"
    run = fleet["run"]
    base_meta = dict(
        date=f"{run[:4]}-{run[4:6]}-{run[6:8]}",
        commit=fleet["commit"],
        jev="live (TypeSafe direct)" if fleet["live"] else "fixture",
        accessibility="off",
        driver=(
            "real loop: Kokoro speech, Parakeet, the coordinator seat loop, "
            "the seat worker on SwayFX"
        ),
    )
    recs = shard_records(run_dir, fleet)
    ran_on: dict[tuple[int, str], str] = {}
    groups: dict[str, list[dict]] = {}
    for host, rep, r in recs:
        ran_on[(rep, r["scenario"])] = host
        groups.setdefault(group_key(fleet["mode"], host, rep), []).append(r)
    hosts = ", ".join(fleet["hosts"])
    jev = "live Jev" if fleet["live"] else "fixture Jev"
    lines = [
        f"# Fleet run {run} ({fleet['mode']}, commit {fleet['commit'][:10]})",
        "",
        f"Wall time {fleet['wall_seconds'] / 60:.1f} min on {hosts}; {jev}; "
        f"repeat {fleet['repeat']}, {fleet['chunk']} scenarios per session; compositor "
        f"{fleet.get('base', 'swayfx')}; "
        + "; ".join(f"{h}: {m}" for h, m in (fleet.get("render") or {}).items())
        + ".",
        "",
        "| set | tasks | steps passed | wrong | first feedback ms p50 / p95 | "
        "verified ms p50 / p95 |",
        "|---|---|---|---|---|---|",
    ]
    cards = []
    per_group = {}
    for g in sorted(groups):
        d = run_dir / "merged" / g
        write_merged(d, groups[g], plan, dict(base_meta, fleet=dict(run=run, set=g)))
        card = score_dir(src, d, fleet["commit"])
        cards.append(card)
        h = headline(card)
        per_group[g] = h
        lines.append(
            f"| {g} | {h['tasks_completed']}/{h['tasks_total']} | "
            f"{h['steps_passed']}/{h['steps_total']} | {h['wrong']} | "
            f"{fmt_ms(h['first_feedback'])} | {fmt_ms(h['verified'])} |"
        )
    lines.append("")
    if fleet["mode"] == "split":
        lines += ["Which host ran each scenario:", ""]
        for (rep, name), host in sorted(ran_on.items()):
            lines.append(f"- {name} (repeat {rep}): {host}")
        lines.append("")
    if len(cards) > 1:
        task_rate, step_rate = pass_rates(cards)
        lines += [
            f"Pass rates over {len(cards)} sets:",
            "",
            "| scenario | task completed | steps that did not always pass (step:rate) |",
            "|---|---|---|",
        ]
        for name in sorted(task_rate):
            shaky = [
                f"{i}:{rt:.2f}" for (n, i), rt in sorted(step_rate.items()) if n == name and rt < 1
            ]
            lines.append(f"| {name} | {task_rate[name]:.2f} | {' '.join(shaky) or '-'} |")
        lines.append("")
    lines += [
        "Shards:",
        "",
        "| shard | host | seconds | status | recorded | peak memory GB |",
        "|---|---|---|---|---|---|",
    ]
    for s in fleet["shards"]:
        lines.append(
            f"| {s['id']} | {s['host']} | {s['seconds']} | {s['status']} | "
            f"{len(s['recorded'])}/{len(s['jobs'])} | {s.get('memory_gb') or '?'} |"
        )
    skipped = [e for e in fleet["events"] if e["kind"] in ("busy", "unfit", "dropped", "gave up")]
    if skipped:
        lines += ["", "Skipped or failed:", ""]
        lines += [f"- {e['host']}: {e['kind']} {e['detail']}" for e in skipped]
    if fleet["failed"]:
        lines += ["", f"Not run anywhere: {fleet['failed']}"]
    text = "\n".join(lines) + "\n"
    (run_dir / "summary.md").write_text(text)
    ran = {f"{name}#{rep}": host for (rep, name), host in ran_on.items()}
    (run_dir / "summary.json").write_text(json.dumps(dict(sets=per_group, ran_on=ran), indent=1))
    return text


def cmd_score(cfg: Config, args):
    print(score_run(cfg, Path(args.run_dir)))


def load_card(path: Path) -> dict:
    path = Path(path)
    if path.is_dir():
        path = path / "scorecard.json"
    return json.loads(path.read_text())


def compare(a: dict, b: dict) -> list[tuple[str, int, str, str]]:
    sa, sb = step_outcomes(a), step_outcomes(b)
    return [(k[0], k[1], sa.get(k, "-"), sb.get(k, "-")) for k in sorted(set(sa) | set(sb))]


def cmd_compare(_cfg, args):
    a, b = load_card(args.a), load_card(args.b)
    rows = compare(a, b)
    same = sum(1 for r in rows if r[2] == r[3])
    print(f"{same} of {len(rows)} steps give the same result\n")
    print(f"| step | {args.label_a} | {args.label_b} |\n|---|---|---|")
    for name, i, x, y in rows:
        mark = "" if x == y else " **differs**"
        print(f"| {name} {i} | {x} | {y}{mark} |")
    for label, card in ((args.label_a, a), (args.label_b, b)):
        h = headline(card)
        print(
            f"\n{label}: tasks {h['tasks_completed']}/{h['tasks_total']}, steps "
            f"{h['steps_passed']}/{h['steps_total']}, first feedback "
            f"{fmt_ms(h['first_feedback'])}, verified {fmt_ms(h['verified'])}"
        )


def main(argv=None):
    ap = argparse.ArgumentParser(
        prog="fleet", description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    ap.add_argument("--config", type=Path, default=CONFIG)
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("hosts")
    p = sub.add_parser("image")
    p.add_argument("--on")
    p = sub.add_parser("ship")
    p.add_argument("--from", dest="source")
    p.add_argument("hosts", nargs="*")
    p = sub.add_parser("prepare")
    p.add_argument("--rev", default="HEAD")
    p.add_argument("--base", nargs="+", default=["swayfx"], choices=["swayfx", "sway"])
    p.add_argument("--hosts", nargs="*")
    p = sub.add_parser("run")
    p.add_argument("--hosts", nargs="*")
    p.add_argument("--live", action="store_true")
    p.add_argument("--repeat", type=int, default=1)
    p.add_argument(
        "--chunk",
        type=int,
        default=1,
        help="scenarios per container session (1: none inherits another's desktop)",
    )
    p.add_argument("--each-host", action="store_true", help="every host runs the whole set")
    p.add_argument("--base", default="swayfx", choices=["swayfx", "sway"])
    p.add_argument("--timeout", type=int, default=3600, help="seconds per shard")
    p.add_argument("--busy-wait", type=int, default=30)
    p.add_argument("scenarios", nargs="*")
    p = sub.add_parser("score")
    p.add_argument("run_dir")
    p = sub.add_parser("compare")
    p.add_argument("a")
    p.add_argument("b")
    p.add_argument("--label-a", default="A")
    p.add_argument("--label-b", default="B")
    args = ap.parse_args(argv)
    cfg = None if args.cmd == "compare" else load_config(args.config)
    commands = dict(
        hosts=cmd_hosts,
        image=cmd_image,
        ship=cmd_ship,
        prepare=cmd_prepare,
        run=cmd_run,
        score=cmd_score,
        compare=cmd_compare,
    )
    commands[args.cmd](cfg, args)


if __name__ == "__main__":
    main()
