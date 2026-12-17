# The rig on every machine at once

[`fleet.py`](fleet.py) runs the end-to-end rig ([../README.md](../README.md))
in containers on several machines, one desktop session per machine at a
time, and scores the shards together with [`score.py`](../score.py): the
same records and the same scorecard a native run gives.

## Pieces

- **The base image** ([Dockerfile](Dockerfile), target `base`): Ubuntu
  26.04, the session's runtime packages, the real applications the
  scenarios open (the GNOME calculator, terminal, text editor and file
  manager, Google Chrome at the workstation's version, Ubuntu's Firefox
  stub as on the workstation), the fonts and themes the fixtures render
  with, Tesseract's English data, Electron 44.4.2 for the T3 stand-in,
  ONNX Runtime 1.24.4 and the speech models copied from the native cache.
  It changes when the Dockerfile or a model changes. Target `build` adds
  the compositor's build dependencies (`compositor/install/packages`) and
  is used only to compile a compositor prefix.
- **The payload** (per commit, mounted read-only, never baked): `ghostd`
  and the e2e test binary built on the workstation, the repository's
  `compositor/` and `tools/desktop-access/` at that commit without the
  held-out scenarios, and the speech every public scenario says, rendered
  natively once. The compositor prefix is keyed by the `compositor/` tree
  and rebuilt in the build image only when that tree changes. A new commit
  ships about 200 MB (debug sections stripped) over rsync; the image does not move.
- **A shard**: one `docker run` of [inside.sh](inside.sh) with a few
  scenarios, the host's render node, the payload mounted where the test
  binary was compiled (it finds `compositor/session` by that path), and
  `/rig/out` for the records. Offline shards run with `--network none`.

## Commands

The host file is local (`~/.config/ghost-rig/hosts.toml`, never
committed; start from [hosts.example.toml](hosts.example.toml)).

```sh
f=tools/desktop-access/e2e/fleet/fleet.py
$f hosts                        # reachable, busy, image present, render node
$f image                        # build both images on the build host
$f ship                         # docker save | ssh docker load to hosts lacking it
$f prepare                      # binaries, prefix, speech for HEAD; rsync to hosts
$f run                          # every public scenario, split across idle hosts
$f run --live --repeat 3        # live Jev, three times over, pass rates
$f run --each-host S1 S2 ...    # every host runs the same set (timings per host)
$f compare RUN_A RUN_B          # step results of two scorecards side by side
$f prepare --base swayfx sway   # also the plain Sway prefix, for machines with no GPU
$f run --base sway --hosts H    # plain Sway (pixman): smoke runs only, not scores
```

One scenario per session is the default (`--chunk 1`): in one long session
a scenario inherits the desktop the previous one left (a focused second
output, for one), so a single-session score and a split score differ by
about 50 steps ([the report](../../../../docs/benchmarks/2026-12-17-fleet-rig.md)).
A session of a one-step scenario takes about 15 s in all.

A host's rendering is set in the host file: the render node and its GPU
(default), `llvmpipe = true` (the render node with Mesa's software
renderer: what a VM with the kernel's `vgem` module would give), or
`software = true` (no `/dev/dri` at all: SwayFX cannot start; only
`--base sway` runs).

`run` writes `/tmp/ghost-fleet-runs/runs/<run>/`: `fleet.json` (which shard
ran where, how long, what failed), `shards/<id>/` (each container's records
and log), `merged/<set>/` (the records of one repeat, or one host and
repeat, with `scorecard.md`, `scorecard.json` and a scratch ledger) and
`summary.md`. It never appends to `docs/benchmarks/ledger/`.

## Rules it keeps

- One session per host at a time. On the workstation the container takes
  the rig's lock and runs on the cores native runs use (`cpuset`, `lock`).
- A host that is unreachable, lacks the image, or records nothing in a
  shard is dropped and its scenarios go to another host, once. A host over
  its load limit or running a listed process (`busy_if`) is skipped until
  it is idle. The summary says which host ran each scenario and what was
  skipped.
- Live runs fetch the decision engine's key on the workstation into the
  runner's memory and hand it to each container on its standard input. It
  is not an argument, an environment variable of `docker run` (Docker keeps
  those in the container's config on disk), a file or a log line.
- Containers, folders and images are the fleet's own (`ghost-rig-*`,
  `~/ghost-rig/`). Nothing else on a host is stopped, removed or pruned.
- Fixture content only: the payload and the records hold the fixtures'
  words and pictures; host names stay in the local host file.
