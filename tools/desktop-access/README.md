# Disposable desktop access lab

Run this from the repo root as an ordinary user.

```sh
tools/desktop-access/smoke.py
```

On Ubuntu 26.04 the prerequisites are `mutter`, `dbus-daemon` (including
`dbus-run-session`), `at-spi2-core`, `python3-gi`, `gir1.2-atspi-2.0` and
`gir1.2-gtk-4.0`. Use the executable directly so it gets system Python and
the distribution's GI bindings. The machine needs a working headless Mutter
backend. The reference run used Mutter 50.1 and GTK 4.22.4.

A successful run exits zero and prints

```text
PASS · Reviewed locally · draft survived dialog: Meet café 東京 on Tuesday. · 1 mock receipt
```

## What the probe exercises

1. Start a private session bus, native Wayland compositor with a 1280 × 720
   virtual output, GTK editor and AT-SPI client. Find the date warning.
2. Insert `café 東京 ` at character offset 5 through EditableText. Compare
   the whole draft, including both sides of the edit.
3. Match the Review draft button by role and name, find its click action by
   name and check that the status label changes.
4. Open a modal with a second Save draft button. Confirm both buttons are
   present, choose Keep editing, wait for the duplicate to disappear and
   verify the entire draft again.
5. Activate Send once. Its only effect is to increment the fixture's receipt
   count. The probe reads the count through AT-SPI.

The probe uses the PID of its own child in a private session. This cannot
establish live focus, voice recognition, real delivery or Ghost's ability to
operate an arbitrary editor. See the [workstation measurements](../../docs/benchmarks/2026-12-15-desktop-access.md)
for the limits of headless focus and coordinates.

## Isolation and failure checks

The launcher builds a clean environment, a temporary home and runtime under
`/tmp/ghost-wayland-*`, an in-memory settings backend and a fresh D-Bus session.
It disables X11 and requires the test socket for its internal commands.
It has no fallback to an existing display. No real input or messaging service
is required.

A missing executable, unavailable GI namespace, compositor failure or unmet
expectation exits nonzero. Inspect the session diagnostics on stderr.
Each observation has a five-second deadline and the session has a 30-second
limit. To check cancellation, interrupt the launcher with Ctrl+C or send it
SIGTERM while Mutter starts. It shuts down the process group and removes its
temporary home, session logs and socket. To check rejection before launch,
`tools/desktop-access/smoke.py probe` from a normal shell should fail with
instructions to invoke the script without arguments.
