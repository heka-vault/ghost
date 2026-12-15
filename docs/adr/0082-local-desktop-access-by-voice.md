# 0082. Local desktop access by voice

- **Status** Accepted 2026-12-15. This decision sets the direction for implementation.
- **Amended** 2026-12-15, the same day, by the operator. The preferred action path in §§2–3 changes: Ghost sees the screen as pixels, acts with the real pointer and keys, and verifies by looking; accessibility interfaces are optional evidence and no capability depends on them; the hooks live in a compositor Ghost controls; judgments go to Jev by default; control is by voice alone with no other hardware; the target is functional parity with Skydive on Linux. See [the north star](../design/ghost-north-star.md) and [the action contract](../design/ghost-see-decide-act.md). Where the sections below disagree, those documents win until this record is rewritten.
- **Scope** One operator’s Ubuntu GNOME Wayland workstation, after login.
- **Builds on** [ADR 0001](0001-personal-self-hosted-on-one-workstation.md), [ADR 0038](0038-the-daemon-ships-inside-the-desktop-app.md), [ADR 0057](0057-not-listening.md), [ADR 0059](0059-the-room-floats-over-the-desktop.md) and [ADR 0081 §10](0081-ghost-is-the-voice-of-a-linked-t3-code-thread.md).
- [Architecture review and milestones](../design/ghost-desktop-access.md) · [Workstation evidence](../benchmarks/2026-12-15-desktop-access.md)

## Problem

A person who cannot use a keyboard or mouse must be able to understand the current
screen, navigate it, write and correct text, add marks and recover when something
changes. A successful action that strands the person at the next dialog is a failed
task. Copying a dictation is useful only if the person can also paste or redirect
it independently.

## Decision

1. **Start with the person’s task.** Treat the desktop as a primary destination
   alongside dictation and T3. Offer a continuous command mode after login, with
   no repeated wake phrase. Include the path into the session in the design.
   Every step must have an accessible continuation, including setup and recovery.
2. **Maintain a current model of the workspace.** Combine accessibility events,
   window geometry, the screen image and application state. Keep the person’s
   place through interruptions. Use OCR or a capable vision model automatically
   when the tree is incomplete. Pick the best performer on actual tasks.
3. **Make equivalent ways to act interchangeable.** Prefer named AT-SPI actions
   and text edits. Add a small GNOME Shell component for window identity,
   workspace control and anchored drawings. Use the portal and libei for pointer
   and keyboard control. Where the standard desktop strands the user, prototype
   a Shell or compositor change. Keep expensive work outside the compositor.
4. **Keep one action owner.** Recheck the intended target and observe the effect.
   A deliberate command such as “send to Dana” is sufficient when unambiguous.
   Ask only to resolve uncertainty. Never replay an uncertain write.
5. **Make stopping independent of reasoning and speech output.** Cancel queued
   actions, release held input and stop movement locally. A voice pause must
   leave a way to resume. True microphone off still closes the microphone.
6. **Remember enough to recover.** Keep task progress, drawings, destinations
   and the last known good action. Recover after a crash by restoring context
   and checking what actually happened. Never resume a drag or submission.
7. **Prove all four workflows together.** Navigation and editing, reading,
   drawing and recovery are equal acceptance criteria. Provide audio-only and
   visual alternatives and a path when speech is unreliable.

This decision supersedes ADR 0081 §10 for the accessibility configuration. The
operator can choose desktop access as the normal login experience. Establish
GNOME’s required grants in accessible setup and reuse them when supported.
Do not interpose a Ghost permission or confirmation step on each task. Give
mode feedback when it helps the person understand what their next words will do.

## Consequences

This expands Ghost’s job beyond the T3 voice interface. It keeps the existing
tray and daemon lifecycle for the first prototype. Desktop control can work without
T3, a model account or the network. First-run permission setup and an unavailable
microphone require deliberate accessibility design. A session process cannot
guarantee access through GDM, the lock screen, a failed desktop or disk unlock.

Start with GNOME as shipped. Consider a small, upstreamable Shell or Mutter
change only after a reproducible task fails through supported interfaces.
A custom session or OS image would need a supported recovery path and continuing
security updates. Replacing Linux or the desktop is not a prerequisite.
