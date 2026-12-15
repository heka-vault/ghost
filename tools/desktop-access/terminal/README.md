# Terminal voice input

Say “type command” followed by a single line. The enrolled Bash displays that
line in Readline. Say “read command exactly” or “spell command” to review it,
“clear the line” to discard it, or “run it” to submit it once. “What is running”
reports the current foreground process group, “interrupt terminal” sends it
SIGINT, and “read the last output” reads a region supplied by the terminal host.

## Evidence and enrollment

| Source | What Ghost can use | Fixture |
| --- | --- | --- |
| Bash private prompt channel | Each primary prompt has a generation. A separate shell-side check compares the exact Readline buffer and prompt generation before stage, clear or submit. Bash reports accepted input through PS0. The adapter also requires a new prompt or a foreground process-group transition. | Owned Bash PTY |
| Linux `/proc/<bash-pid>/stat` | The enrolled shell's process start, session, group and controlling TTY identify it. The foreground group detects ownership changes, even when the PTY continues to display the old prompt. Shell builtins may run in the shell's group, so only private prompt evidence enables writes. | Owned Bash PTY |
| OSC 133 A/B/C/D | A PTY renderer can use these to identify output regions for readback. Program output can include the same sequences, so they cannot authorize input. | Owned Bash PTY |
| VTE AT-SPI Terminal role and Text | Allows reading rendered text. The probe exposes neither EditableText nor the OSC 133 marks through Text. A role, caret or visible prompt alone cannot prove ownership of a writable shell line. | Isolated VTE widget over a private AT-SPI bus |
| GNOME Terminal and Ptyxis | App-specific focus, role and exposure of Text are workstation checks. Treat discovered terminal text as read-only evidence. | Pending on the intended GNOME Wayland workstation |

The backend owns the PTY input and an anonymous full-duplex Unix socket with
the Bash endpoint on FD 9. Start a dedicated interactive Bash whose process
group and session lead its controlling terminal. Use `--noprofile --rcfile
<file> -i`, a clean environment, and `INPUTRC=/dev/null`. The Rust module
exports the contents for the rc file as `BASH_RC`. Preserve visible output in
the terminal host and drain the nonblocking PTY master even while the worker
waits for action evidence. Only pass the enrolled shell to the voice session
while it owns the intended terminal. An unsupported terminal can retain a
private review draft. It has no portal, clipboard, paste or Enter fallback.

The host and controlled Bash environment are trusted parts of this prototype.
In particular, it cannot enroll an arbitrary tab, accept parallel PTY input,
or promise isolation from a command that deliberately reconfigures Bash,
Readline or the inherited channel. Start new enrollments with a new identity.
Syntax that opens Bash's continuation prompt leaves delivery uncertain and
disarms the draft. A slow builtin without a foreground transition or a return
to the prompt also leaves delivery uncertain. Check the foreground and output
before deciding what to do. “Clear the line” can discard a retained local
draft after uncertainty. It only claims to clear the shell line when the
backend confirms the exact edit.

## Disposable checks

From the repository root:

```sh
python3 -B tools/desktop-access/terminal/run.py
/usr/bin/python3 -IB tools/desktop-access/terminal/vte.py
```

The first command builds the module with standalone Rust, runs its unit checks
and launches a disposable shell with one mock command. The mock writes a
temporary receipt. The PTY run covers a multiline payload, an embedded return,
an escape sequence, a stale prompt, a changed buffer, a foreground process
and its interrupt, clear, exact readback, spelling, output and a continuation
prompt with a second run request. It ends with exactly one receipt. The VTE
probe uses Xvfb and a private D-Bus session. Both fixtures use synthetic text
and temporary directories.
