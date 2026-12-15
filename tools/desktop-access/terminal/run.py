#!/usr/bin/env python3
"""Build and run the Rust terminal checks against an owned, disposable Bash PTY."""

import fcntl
import os
import pty
import select
import signal
import socket
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent


def main():
    with tempfile.TemporaryDirectory(prefix="ghost-terminal-") as directory:
        work = Path(directory)
        driver = work / "fixture"
        tests = work / "tests"
        for output, flags in [(tests, ["--test"]), (driver, [])]:
            subprocess.run(
                ["rustc", "--edition", "2024", *flags, str(HERE / "fixture.rs"), "-o", output],
                check=True,
            )
        subprocess.run([tests], check=True, timeout=10)

        receipt = work / "receipt"
        rc = work / "bashrc"
        rc.write_text(
            subprocess.check_output([driver, "--bashrc"], text=True)
            + '\nghost_mock() { printf "one execution\\n" >> "$GHOST_RECEIPT"; '
            + 'printf "mock output\\n"; }\n'
        )
        parent, child = socket.socketpair()
        pid, master = pty.fork()
        if pid == 0:
            parent.close()
            os.dup2(child.fileno(), 9, inheritable=True)
            os.execve(
                "/bin/bash",
                ["bash", "--noprofile", "--rcfile", str(rc), "-i"],
                {
                    "HOME": directory,
                    "PATH": "/usr/bin:/bin",
                    "INPUTRC": "/dev/null",
                    "TERM": "xterm-256color",
                    "LC_ALL": "C.UTF-8",
                    "GHOST_RECEIPT": str(receipt),
                },
            )
        child.close()
        try:
            if not select.select([parent], [], [], 3)[0]:
                raise RuntimeError("Bash did not report its first prompt")
            fcntl.fcntl(master, fcntl.F_SETFL, fcntl.fcntl(master, fcntl.F_GETFL) | os.O_NONBLOCK)
            subprocess.run(
                [driver, str(pid), str(master), str(parent.fileno()), receipt],
                pass_fds=(master, parent.fileno()),
                check=True,
                timeout=10,
            )
        finally:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            os.waitpid(pid, 0)
            os.close(master)
            parent.close()


if __name__ == "__main__":
    main()
