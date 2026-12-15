# A Ghost session on wlroots

Proposal for the logged-in, unlocked workstation · [Lab results](../research/display-stack.md) · [Voice action contract](ghost-see-decide-act.md)

**Make a Ghost-controlled Wayland session the primary target.** Start with
a small maintained patch to Sway on wlroots. Keep the current GNOME session
available for daily use and rollback until the new session passes the day
trial. Support GNOME as a second backend through the existing portal worker
and authenticated Shell helper. Call out unavailable operations there.
Changing sessions always ends a grant. Never fall through to XTest, a
private Mutter interface or uinput when a grant disappears.

The decisive requirement is to see the app under a visible mark and make a
last check against the *same* scene and input route before a press. The
[prototype](../../tools/desktop-access/stack/hook.c) sampled a rendered
buffer, chose a point and delivered motion inside Sway. It also drew after
sampling. Stock layer-shell and Shell overlays turned up in the observer.
The experiment warrants a source patch. It does not warrant shipping the
interposer, assuming universal text delivery or moving the workstation yet.
Record the change to [ADR 0082](../adr/0082-local-desktop-access-by-voice.md)
before rollout.

## Smallest useful system

Keep Sway's backend, output management, Xwayland integration, window rules,
shell protocols and seat. Maintain three changes against a pinned release.

1. **Render twice only where needed.** Retain one clean scene per output,
   including app popups, notifications and panels. Export read-only,
   fenced buffers from a bounded pool plus damage, transform, scale, output
   ID, monotonic sample time, presentation feedback and sequence. Capture
   every composited update even when the consumer is slow. Count skipped
   exports, discard stale work and require a new baseline after a gap.
   Force composition while observing, including fullscreen and video.
   Copy or blend to a separate presentation target for Ghost marks, numbers,
   trail and software cursor. Never recycle ink into the clean scene.
   Damage both old and new ink bounds. Send cursor sprite, hotspot and
   position separately, including hardware cursor moves without a redraw.
   Test GPU fences, color conversion, protected surfaces, VRR and hotplug.
   Treat protected or unmappable pixels as unavailable.
2. **Own the final input check.** On the compositor thread maintain one
   epoch for output mapping, workspace, focus, stack, popups, grabs,
   constraints and surface lifetime. Return opaque identities, bounds,
   clipping, z-order, pointer hit and actual keyboard destination. Include
   subsurfaces and Xwayland. Resolve coordinates through the inverse output
   transform and the normal seat hit test. Reject mismatched epochs,
   expired permits, ambiguous grabs and unseen changes. Route motion,
   relative motion, buttons, wheel steps, continuous axes and keys through
   normal compositor handling. After hover, re-evaluate before pressing.
   Consume a single-use permit before delivery. A delivered event still
   needs an observed application outcome.
3. **Bind the seat to one revocable connection.** The session launcher
   passes a private socket pair to the compositor and local seat supervisor.
   Give Stop a separate high-priority eventfd, with an atomic cancellation
   generation checked before each event. Keep a per-device ledger of
   Ghost-held keys, modifiers, buttons and scrolling. On Stop, owner loss,
   focus loss, surface death, lock, session switch or heartbeat expiry,
   invalidate pending work first, end axes, release only Ghost-owned state
   and acknowledge the last serial. A release can commit a drag. Report an
   uncertain outcome and never replay it. Already queued client events
   cannot be recalled. Test a stalled compositor separately. A watchdog
   can terminate a hung session but cannot promise a timely release to
   an unresponsive client.

Keep voice, OCR, models and application logic outside the compositor. The
local voice owner runs continuously in command mode, independently of key
grabs, foreground apps, playback and worker queues. Stop preempts normal
recognition locally. Pause leaves spoken resume available. Microphone off
closes capture and cannot hear resume. Do not introduce a hardware recovery
requirement. Preserve the existing voice path and its feedback during worker
restart. When applications crash, drop their identities. When the observer
or voice worker restarts, reauthenticate, refresh the scene and return
disarmed. A compositor crash generally disconnects Wayland clients.
Restarting Ghost's layer independently is a requirement for the worker.
Transparent compositor restart remains open.

### Literal text

Keep a persistent, valid seat keymap. Use ordinary keys for shortcuts.
For a literal, prefer a compositor input-method commit to the focused,
enabled text-input client with a fresh serial. Test preedit and surrounding
selection first. Many clients never enable that protocol. Where paste is
known to be appropriate, offer a transient UTF-8 selection, deliver the
correct paste chord and watch the requested MIME transfer and resulting
edit. Preserve the previous owner through a compositor-side selection
proxy only if its lifetime and confidentiality can be guaranteed. Never
read the old clipboard into a log, overwrite a newer selection, feed a
terminal a newline implicitly, or paste into an unknown or sensitive
destination. The lab used a throwaway clipboard.

For remaining targets test a stable Unicode keymap and application-neutral
input method bridge. A client can ignore composition, paste or arbitrary
keysyms. Chrome corrupted an emoji in the direct keyboard trial. Keep the
draft, announce missing proof and offer spoken correction. A successful
transfer alone cannot establish the intended edit. Universal Unicode
entry remains an acceptance gap.

## Installation, daily use and reversal

Build versioned packages for the compositor patch, its matching wlroots,
the session launcher, a minimal panel and notification service, a polkit
agent, Xwayland, PipeWire/WirePlumber, GTK and wlroots portal backends,
and the existing Ghost daemon and worker. Use a separate desktop ID,
portal configuration and XDG settings directory. Rehearse in a VM first.
An installer would register **Ghost** alongside Ubuntu under
`/usr/share/wayland-sessions/`, preserving GDM and the Ubuntu packages.
Start the seat and voice owner from the session launcher, with the private
capability established before app autostart. Prevent a second Ghost from
starting. Keep the last working version selectable.

On a running unlocked desktop, a spoken setup action should stage a
one-login session preference through a narrowly scoped installer, explain
unsaved work and allow spoken cancellation. Validate that preference with
GDM on a disposable account before enabling it. A failed readiness check
must restore the prior preference for the next login. Provide “return to
Ubuntu” while Ghost is healthy, restore the preference first, and let the
operator decide when to log out. GDM's session menu also permits choosing
Ubuntu at login. Login itself is outside the voice contract. Automatic
preference switching and rollback are proposed, untested integration work.
No installation or session switch occurred in this trial.

Default to floating windows and voice-accessible workspaces. GNOME
Overview, extensions, Shell dialogs and Settings integration go away in
this session. Supply spoken equivalents for app launch, switching, output
layout, notifications, volume and portal recovery. Verify screen sharing,
clipboard managers, input methods, password prompts, suspend, fractional
scale, tray, browser GPU acceleration and terminal shortcuts. Run native
Wayland first. Isolate legacy Xwayland clients where possible. Do not
change T3 or require an app plugin.

## Containment

The private endpoint can read passwords and act as the operator. Keep it
out of the environment, public D-Bus, Sway IPC and ordinary Wayland
globals. Filter screencopy, data control, virtual devices, input methods
and foreign-toplevel access by client capability. Disable or mediate
ordinary Sway IPC and separately audit portal grants. A stock Sway socket
or a same-UID check alone defeats this design. Restrict descriptor
inheritance, ptrace and core dumps. Confine the supervisor with an AppArmor
profile, no network, no general filesystem access and bounded messages.
Keep pixels local and ephemeral. Separate OCR from dispatch. Untrusted
screen text and classifier output cannot mint permits. Show a compositor
owned recording indicator and enforce lock revocation inside the compositor.
The session needs ordinary logind device access only. Never grant the
daemon general input-group or DRM master privileges.

## Build and acceptance order

1. In headless Sway replace the lab hook with a source-level render tap,
   clean and marked targets, stable virtual seat and local cancellation
   ledger. Reproduce the paired pixel trial on both outputs and prove a
   moving mark never enters clean frames, including partial damage. Kill
   the worker mid-drag and verify release plus a fresh disarmed connection.
   This is the first working milestone.
2. Wire the existing worker to that private transport behind the same
   single action owner. Replay stale hover, focus theft, popup, remap,
   lost delivery and crash tests. Demonstrate “click Review draft” stopping
   when a menu covers it, and persistent spoken numbers over a changing
   editor without observing the numbers as text.
3. Run a text and shortcut matrix including GTK4, Chromium, Electron,
   terminals, raw-key clients, IMEs and Xwayland. Require exact independent
   field evidence, including combining marks and multi-codepoint emoji.
   Demonstrate spoken correction after an uncertain write without replay.
4. On a spare machine test physical mixed-scale outputs, GPU load, lock
   boundaries, worker death, audio contention, grants, rollback and a full
   voice-only day. Measure from labeled speech end as well as detection,
   count every missed Stop, and apply the existing 300 ms motion and
   250 ms Stop p95 goals. Keep GNOME primary on the workstation until
   these gates pass.
