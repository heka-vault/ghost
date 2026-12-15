# What Ghost can reach on this workstation

Measured on 2026-12-15 for the [desktop access review](../design/ghost-desktop-access.md).
These are feasibility checks. They establish neither recognition accuracy nor reliable
control of arbitrary apps. No screen, clipboard, document or control contents from
the operator’s session were collected during the review.

## Workstation

Ubuntu 26.04.1, Linux 7.0.0-44, GNOME Shell and Mutter 50.1, Wayland, two
advertised outputs, XWayland 24.1.10. Intel i5-11600K, 12 logical CPUs, about
61 GiB usable RAM, UHD 750 integrated graphics. The older hardware description
in ADR 0001 understates available memory. Plan for CPU inference alongside live
audio. No discrete GPU was evident in the PCI inventory.

Ghost 2026.12.5 was running with the local changes on top of 8702ba7e. Status
reported passive, models ready, ONNX wake. No T3 voice socket was present and
the running daemon did not have the T3 command switch set. GNOME toolkit
accessibility was enabled. The screen reader switch was off. Orca 50.3,
Speech Dispatcher 0.12.1 and AT-SPI 2.60.4 were installed. The Ghost Shell
extension files were present under the user’s extensions folder. Shell did
not list the extension and its session bus name had no owner. The earlier
live focus check found registered Chrome and T3 Code applications but no
verifiable editor in their exposed trees. That observation applies to those
running instances, not every Electron app.

## What an ordinary client was offered

Read the public portal interfaces with `gdbus introspect` on
`org.freedesktop.portal.Desktop` at `/org/freedesktop/portal/desktop`.
No portal session was requested. A disposable Wayland client enumerated
registry names and versions without binding an output or requesting pixels.

| Interface | Advertised here | What still needs testing |
|---|---|---|
| ScreenCast v5 | Source mask 7, cursor modes 7, OpenPipeWireRemote | Window vs monitor grant, restore, scale, cropping, source closure |
| RemoteDesktop v2 | Device mask 7, NotifyPointer*, keyboard, touch and ConnectToEIS | Actual grants, absolute mapping, cancellation and release on disconnect |
| Screenshot v2 | Screenshot and PickColor | Returns a URI. Prefer PipeWire frames for continuous reading and tracking changes. |
| Clipboard v1 | Selection transfer through a remote desktop session | No new clipboard access needed for reading |
| InputCapture v1 | Capture of input devices | Wrong direction for voice-generated actions |
| GlobalShortcuts v1 | Bind, list and configure | Useful for optional switches, insufficient as the only way out |
| Wayland globals | Fractional scale, text input v3 and pointer warp | No layer shell, foreign toplevel list, global virtual keyboard or image-copy-capture global advertised to this client |

Portal service versions were xdg-desktop-portal 1.21.1 and GNOME backend
50.0. PipeWire 1.6.2, WirePlumber 0.5.13 and libei 1.5.0 were installed.
A service advertising a method does not establish permission or a successful
end-to-end operation. The two outputs were counted without collecting names,
positions or images.

## Isolated accessibility experiments

A temporary home, runtime folder and session bus kept the fixture separate from
the real desktop. Enable AT-SPI only on the test bus. Run a headless Mutter
50.1 with `--wayland --headless --no-x11 --virtual-monitor 1280x720` and a
private Wayland socket. Launch each fixture as a child on that socket with
`GDK_BACKEND=wayland`, `GTK_A11Y=atspi` and the Cairo renderer. The Python
GI client used the test process ID to constrain traversal and writes. A separate
Xvfb run exercised GTK 3 and 4 on X11. The checks did not need microphone,
screen capture, clipboard, pointer or keyboard input.

1. Give a GTK window an entry containing `A B`, a button called “Review draft”
   and a “Waiting” label. Have the button change the label to “Reviewed locally”.
2. Match the button by name **and role**, enumerate its named actions, call
   `Action.DoAction` for the click and check the changed label. Read the entry
   through Text, insert `café 東京` at character offset 2 with the UTF-8 byte
   length, then compare the complete synthetic result to `A café 東京B`.
3. Launch GNOME Text Editor 50.1 with `--standalone` on a temporary file
   containing “Call Dana on Tuesday.” Find the unique child of the test
   process exposing Text and EditableText with that exact fixture. Insert
   `café 東京 ` at offset 5. Check for “Call café 東京 Dana on Tuesday.” in
   the buffer and check that the file remains unchanged. Close without saving.

| Observation | GTK 3.24.52 | GTK 4.22.4 |
|---|---|---|
| Matching nodes named “Review draft” | One button | Button and its child label |
| Declared actions | Button has click | Button has click. Label advertises eight other actions, including clipboard and link operations. |
| Named button activation changed the label | Yes | Yes |
| Unicode insertion kept both sides of the edit | Yes | Yes |
| Button origin reported in screen / window coordinates under headless Mutter | (26, 98) / (26, 98) | (0, 0) / (0, 77) |

The native text editor exposed Text, EditableText and Component. Both text
checks passed. In these headless runs the entries reported editable and showing,
but the sampled states lacked focused on the entry and active on the frame.
The test knew its own child and fixture. **Ghost’s live identity check would
correctly decline those targets.** PID matching alone is unsafe for real use.
The coordinate results also rule out assuming a usable global origin for every
control. There was no attempt to click those coordinates.

## Synthetic OCR

Generated two 840 × 240 RGB images in memory with Pillow. On background
`#22232a`, place six 234 × 70 rounded rectangles filled `#353741` in two rows
of three. Use DejaVu Sans, text `#f9f8fd`, at 14 px and 24 px. Labels in order
were “Save draft”, “Send now”, “Cancel”, “Send later”, “Next”, “Save draft”.
Pass each PNG to `OMP_THREAD_LIMIT=2 tesseract stdin stdout -l eng --psm 11 tsv`.
Time the subprocess through receipt of TSV, excluding image generation.

Both cases returned all ten words in order including both copies of “Save draft”.
The single observations were 109 ms at 14 px and 100 ms at 24 px. English and
orientation data were installed. These tiny, high-contrast samples say nothing
about full-screen latency, icon understanding, disabled controls, unusual fonts
or real-world accuracy. OCR cannot tell which “Save draft” the person meant.

## Next measurements

Use test documents in a normal session for focus, the actual T3
composer and IME, two monitors with unequal scaling, and a changing dialog.
Measure microphone-to-action and stop-to-last-input separately from OCR time.
Verify passive wake and barge-in under load. Record outcomes, timings and
enough context to replay a failure, including the screen state, intended
target and observed effect.
