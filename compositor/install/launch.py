#!/usr/bin/python3 -I
"""GDM session supervisor. Private seat descriptors only cross into Sway and ghostd."""

import ctypes
import fcntl
import os
import re
import resource
import select
import signal
import socket
import subprocess
import sys
import tempfile
from pathlib import Path

PR_SET_DUMPABLE = 4
PREFIX = Path(__file__).resolve().parents[1]
PACKAGED = PREFIX == Path("/usr/lib/ghost-desktop")
DATA = Path("/usr/share/ghost-desktop") if PACKAGED else PREFIX / "share/ghost"
HOME = Path.home()
RUNTIME = Path(os.environ["XDG_RUNTIME_DIR"])
COMMAND = RUNTIME / "ghost-session-control.sock"
ENV = os.environ.copy()
# Accessibility as evidence (docs/benchmarks/2026-12-17-accessibility-evidence.md):
# the person's own session bus already carries the accessibility bus, so the
# switch decides only whether Ghost's worker reads it and whether Chromium
# (through ghost-open) and Qt are asked to build their trees. Off by default.
# Off (unset or anything but on) leaves the environment as it was.
if ENV.get("GHOST_DESKTOP_ACCESSIBILITY") == "on":
    ENV["QT_LINUX_ACCESSIBILITY_ALWAYS_ON"] = "1"
else:
    ENV.pop("GHOST_DESKTOP_ACCESSIBILITY", None)


def spawn(argv, *, env=ENV, descriptors=()):
    for target, fd in enumerate(descriptors, 80):
        os.dup2(fd, target)
    try:
        return subprocess.Popen(
            argv,
            env=env,
            pass_fds=range(80, 80 + len(descriptors)),
            start_new_session=True,
        )
    finally:
        os.closerange(80, 80 + len(descriptors))


def stop(process):
    if process is None:
        return
    try:
        os.killpg(process.pid, signal.SIGTERM)
        process.wait(timeout=5)
    except ProcessLookupError:
        pass
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)
        process.wait()


def endpoints(stop_fd=None):
    control, peer = socket.socketpair(type=socket.SOCK_SEQPACKET)
    frames, stream = socket.socketpair(type=socket.SOCK_SEQPACKET)
    if stop_fd is None:
        stop_fd = os.eventfd(0, os.EFD_NONBLOCK | os.EFD_CLOEXEC)
    pixels = os.memfd_create("ghost-clean", os.MFD_CLOEXEC)
    os.ftruncate(pixels, 8 * 36 * 1024 * 1024)
    reader = os.open(f"/proc/self/fd/{pixels}", os.O_RDONLY)
    return (
        (control, frames, stop_fd, reader),
        (peer, stream, stop_fd, pixels),
    )


def numbers(ends):
    return [item if isinstance(item, int) else item.fileno() for item in ends]


def close(ends, *, keep=()):
    for item in ends:
        if item not in keep:
            if isinstance(item, int):
                os.close(item)
            else:
                item.close()


def renew(line, broker):
    """Hand Ghost new seat endpoints for its next worker (ADR 0082 cycle 3).

    Ghost sends "N" with its Stop eventfd after shutting its control socket.
    Sway revokes the seat and says "D" on the broker; the new endpoints share
    that Stop, so Ghost's existing Stop handles keep reaching Sway. A failure
    answers "F" and Ghost asks again with its next request.
    """
    try:
        message, fds, _flags, _address = socket.recv_fds(line, 1, 1)
    except OSError:
        return False
    if not message:
        return False
    owner = None
    try:
        if message != b"N" or len(fds) != 1:
            raise RuntimeError("malformed renewal request")
        if broker.recv(1) != b"D":
            raise RuntimeError("Sway did not revoke the worker's connection.")
        owner, compositor = endpoints(stop_fd=fds[0])
        try:
            socket.send_fds(broker, [b"R"], numbers(compositor))
        finally:
            close(compositor, keep=(owner[2],))
        if broker.recv(1) != b"R":
            raise RuntimeError("Sway refused the renewed endpoints.")
        socket.send_fds(line, [b"R"], numbers(owner))
    except (OSError, RuntimeError) as error:
        print(f"Could not renew Ghost's seat: {error}", file=sys.stderr)
        try:
            line.send(b"F")
        except OSError:
            pass
    finally:
        if owner is not None:
            close(owner)
        else:
            for fd in fds:
                os.close(fd)
    return True


def configure_apps(directory):
    """Shadow packaged launchers for supported Ozone apps within this session."""
    data_dirs = ENV.get("XDG_DATA_DIRS", "/usr/local/share:/usr/share")
    pattern = re.compile(
        r"(?:com\.t3tools\.T3Code|t3(?:-code)?|com\.google\.Chrome|google-chrome(?:-stable)?"
        r"|chromium(?:-browser)?|slack|discord)\.desktop",
        re.I,
    )
    wrapper = str(PREFIX / "bin/ghost-ozone").replace("\\", "\\\\").replace('"', '\\"')
    apps = directory / "applications"
    apps.mkdir()
    user_data = Path(ENV.get("XDG_DATA_HOME", HOME / ".local/share"))
    for root in [user_data, *map(Path, data_dirs.split(":"))]:
        for desktop in (Path(root) / "applications").glob("*.desktop"):
            # User entries take precedence over XDG_DATA_DIRS, so expose
            # those entries under a separate Wayland launcher ID.
            target = apps / (f"ghost-wayland-{desktop.name}" if root == user_data else desktop.name)
            if not pattern.fullmatch(desktop.name) or target.exists():
                continue
            content = desktop.read_text()
            if root == user_data:
                content = re.sub(r"^Name=(.+)$", r"Name=\1 (Wayland)", content, count=1, flags=re.M)
            content = re.sub(r"^Exec=", lambda _: f'Exec="{wrapper}" ', content, flags=re.M)
            content = re.sub(
                r"^DBusActivatable=true$", "DBusActivatable=false", content, flags=re.M
            )
            target.write_text(content)
    ENV["XDG_DATA_DIRS"] = f"{directory}:{PREFIX}/share:{data_dirs}"


def ghost_command():
    deployment = Path(ENV.get("GHOST_RUNTIME_DIR", HOME / ".local/share/ghost/runtime")) / "current"
    binary = deployment / "bin/ghostd"
    env = dict(ENV, GHOST_LAUNCHER="session", GHOST_PARENT_PID=str(os.getpid()))
    if not PACKAGED and binary.is_file():
        deployment = deployment.resolve()
        binary = deployment / "bin/ghostd"
        env["GHOST_INFRA_DIR"] = str(deployment / "src/infra")
        ort = deployment / "lib/libonnxruntime.so.1.24.4"
        if ort.exists():
            env["ORT_DYLIB_PATH"] = str(ort)
    else:
        binary = Path("/usr/bin/ghostd")
    return binary, env


def start_ghost(owner):
    binary, env = ghost_command()
    api = Path(ENV.get("GHOST_API_SOCKET", RUNTIME / "ghost/api.sock"))
    if api.is_socket():
        with socket.socket(socket.AF_UNIX) as probe:
            probe.settimeout(1)
            try:
                probe.connect(str(api))
            except ConnectionRefusedError:
                pass
            else:
                raise RuntimeError(
                    "Ghost already owns the control socket. Stop the other Ghost first."
                )
    if not os.access(binary, os.X_OK):
        raise RuntimeError(
            "Install a Ghost build with compositor worker support or deploy a matching commit."
        )
    capability = subprocess.run(
        [binary, "desktop-session-abi"],
        env=env,
        timeout=5,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        check=False,
    )
    if capability.returncode or capability.stdout.strip() != b"2":
        raise RuntimeError(
            f"{binary} does not take this session's descriptors (ABI 2). "
            "Install Ghost and Ghost Desktop from the same release."
        )
    subprocess.run([binary, "restore-volumes"], env=env, timeout=10, check=False)
    # ABI 2: the four endpoints at 80-83 and Ghost's renewal line at 84.
    line, peer = socket.socketpair(type=socket.SOCK_SEQPACKET)
    try:
        ghost = spawn(
            [binary, "run"],
            env=dict(env, GHOST_SEAT_RENEWAL="84"),
            descriptors=numbers(owner) + [peer.fileno()],
        )
    except BaseException:
        line.close()
        raise
    finally:
        peer.close()
    return ghost, line


def launch(directory):
    for var in ("WAYLAND_DISPLAY", "DISPLAY", "SWAYSOCK", "WLR_BACKENDS", "WLR_RENDERER"):
        ENV.pop(var, None)
    ENV.update(
        XDG_CURRENT_DESKTOP="Ghost",
        XDG_SESSION_DESKTOP="ghost",
        XDG_SESSION_TYPE="wayland",
        ELECTRON_OZONE_PLATFORM_HINT="wayland",
        MOZ_ENABLE_WAYLAND="1",
        GHOST_SHELL_ADOPT_ONLY="1",
        XCURSOR_THEME="Yaru",
        XCURSOR_SIZE="24",
        PATH=f"{PREFIX}/bin:{ENV.get('PATH', os.defpath)}",
    )
    configure_apps(directory)
    config = directory / "sway.conf"
    pieces = DATA / "desktop"
    user_config = Path(ENV.get("XDG_CONFIG_HOME", HOME / ".config"))
    session_config = user_config / "ghost-session"

    def desktop_config(name):
        override = session_config / name
        return override if PACKAGED and override.is_file() else pieces / name

    fx = (PREFIX / "bin/ghost-base").read_text().strip() == "swayfx"
    ENV["GHOST_THEME"] = (pieces / ".ghost-theme").read_text().strip()
    dracula = ENV["GHOST_THEME"] == "dracula"
    if dracula:
        assets = pieces / "dracula/share"
        ENV.update(
            GTK_THEME="Dracula",
            XCURSOR_THEME="Dracula-cursors",
            XCURSOR_PATH=f"{assets}/icons:/usr/share/icons",
            XDG_DATA_DIRS=f"{assets}:{ENV['XDG_DATA_DIRS']}",
        )
    production_config = desktop_config("sway/config")
    ENV.update(
        QT_STYLE_OVERRIDE="kvantum",
        GSETTINGS_BACKEND="keyfile",
        XDG_CONFIG_DIRS=f"{pieces}:{ENV.get('XDG_CONFIG_DIRS', '/etc/xdg')}",
    )
    config.write_text((DATA / "sway.conf").read_text() + production_config.read_text())
    outputs = session_config / "outputs.conf"
    if outputs.is_file():
        with config.open("a") as file:
            file.write("\n" + outputs.read_text() + "\n")

    owner, compositor = endpoints()
    broker, sway_broker = socket.socketpair(type=socket.SOCK_SEQPACKET)
    ime, sway_ime = socket.socketpair(type=socket.SOCK_SEQPACKET)
    broker.settimeout(3)
    sway = ghost = line = None
    children = []
    activation = []
    activated = False
    try:
        sway = spawn(
            [PREFIX / "bin/sway", "-c", config],
            env=dict(
                ENV if PACKAGED else dict(ENV, LD_LIBRARY_PATH=str(PREFIX / "lib")),
                WLR_RENDERER="gles2" if fx else "pixman",
                LIBSEAT_BACKEND="logind",
                WLR_SCENE_DISABLE_DIRECT_SCANOUT="1",
            ),
            descriptors=numbers(compositor) + [sway_ime.fileno(), sway_broker.fileno()],
        )
        close(compositor, keep=(owner[2],))
        sway_ime.close()
        sway_broker.close()
        owner[0].settimeout(15)
        wayland, display = owner[0].recv(128).rstrip(b"\0").decode().split(" ", 1)
        if "/" in wayland or not (RUNTIME / wayland).is_socket():
            raise RuntimeError("Sway did not announce a Wayland socket.")
        owner[0].settimeout(None)
        ENV.update(WAYLAND_DISPLAY=wayland, DISPLAY=display)
        ipc = RUNTIME / f"sway-ipc.{os.getuid()}.{sway.pid}.sock"
        if ipc.is_socket():
            ENV["SWAYSOCK"] = str(ipc)
        activation = [
            "WAYLAND_DISPLAY",
            "DISPLAY",
            "XDG_CURRENT_DESKTOP",
            "XDG_SESSION_DESKTOP",
            "XDG_SESSION_TYPE",
            "XDG_DATA_DIRS",
            "ELECTRON_OZONE_PLATFORM_HINT",
            "XCURSOR_THEME",
            "XCURSOR_SIZE",
        ]
        activation.extend(
            key
            for key in (
                "XDG_CONFIG_DIRS",
                "QT_STYLE_OVERRIDE",
                "GSETTINGS_BACKEND",
                "XCURSOR_PATH",
                "GTK_THEME",
            )
            if key in ENV
        )
        subprocess.run(
            ["dbus-update-activation-environment", "--systemd", *activation],
            env=ENV,
            check=True,
            timeout=15,
        )
        activated = True
        subprocess.run(
            [
                "systemctl",
                "--user",
                "start",
                "pipewire.socket",
                "pipewire-pulse.socket",
                "wireplumber.service",
            ],
            env=ENV,
            check=True,
            timeout=20,
        )
        subprocess.run(
            [
                "systemctl",
                "--user",
                "try-restart",
                "xdg-desktop-portal.service",
                "xdg-desktop-portal-gtk.service",
                "xdg-desktop-portal-wlr.service",
            ],
            env=ENV,
            timeout=20,
        )
        lock = "swaylock -f -c 282a36" if dracula else "swaylock -f -c 131e2a"
        background = "#282a36" if dracula else "#131e2a"
        wallpaper = Path("/usr/share/backgrounds/mizuno-as-Big_Dipper.jpg")
        if dracula or not wallpaper.is_file():
            children.append(spawn(["swaybg", "-c", background]))
        else:
            children.append(spawn(["swaybg", "-i", wallpaper, "-m", "fill"]))
        for argv in (
            ["/usr/lib/policykit-1-gnome/polkit-gnome-authentication-agent-1"],
            ["nm-applet", "--indicator"],
            ["blueman-applet"],
            [
                "swayidle",
                "-w",
                "timeout",
                "600",
                lock,
                "before-sleep",
                lock,
            ],
            ["mako", "--config", desktop_config("mako/config")],
            [
                "waybar",
                "-c",
                desktop_config("waybar/config.jsonc"),
                "-s",
                desktop_config("waybar/style.css"),
            ],
        ):
            try:
                children.append(spawn(argv))
            except OSError as error:
                print(f"Could not start {argv[0]}: {error}", file=sys.stderr)
        # Ghost's drawn state: a second, overlay-layer bar that follows the
        # daemon's state file with this deployment's own ghostd.
        try:
            children.append(
                spawn(
                    [
                        "waybar",
                        "-c",
                        desktop_config("waybar/ghost-state.jsonc"),
                        "-s",
                        desktop_config("waybar/ghost-state.css"),
                    ],
                    env=dict(ENV, GHOST_DESKTOP_GHOSTD=str(ghost_command()[0])),
                )
            )
        except OSError as error:
            print(f"Could not start Ghost's state mark: {error}", file=sys.stderr)

        with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as commands:
            COMMAND.unlink(missing_ok=True)
            commands.bind(str(COMMAND))
            commands.settimeout(0.5)
            request = b"start"
            while sway.poll() is None:
                if ghost is not None and ghost.poll() is not None:
                    print(
                        f"Ghost exited with status {ghost.returncode}. "
                        "Use ghost-session start to restart."
                    )
                    stop(ghost)
                    ghost = None
                if request == b"stop" and ghost is not None:
                    stop(ghost)
                    ghost = None
                if ghost is None and line is not None:
                    line.close()
                    line = None
                if request == b"start" and ghost is None:
                    try:
                        if owner is None:
                            if broker.recv(1) != b"D":
                                raise RuntimeError("Sway did not revoke the previous worker.")
                            owner, compositor = endpoints()
                            try:
                                socket.send_fds(broker, [b"R"], numbers(compositor))
                            finally:
                                close(compositor, keep=(owner[2],))
                            if broker.recv(1) != b"R":
                                raise RuntimeError("Sway refused the replacement worker.")
                        ghost, line = start_ghost(owner)
                        close(owner)
                        owner = None
                    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
                        print(f"Could not start Ghost: {error}", file=sys.stderr)
                request = b""
                ready, _, _ = select.select([commands] + ([line] if line else []), [], [], 0.5)
                if line in ready and not renew(line, broker):
                    line.close()
                    line = None
                if commands in ready:
                    try:
                        request = commands.recv(32)
                    except TimeoutError:
                        request = b""
    finally:
        COMMAND.unlink(missing_ok=True)
        for process in [ghost, *children, sway]:
            stop(process)
        if owner is not None:
            close(owner)
        if line is not None:
            line.close()
        if activated:
            try:
                subprocess.run(
                    [
                        "dbus-update-activation-environment",
                        "--systemd",
                        *(f"{key}={os.environ.get(key, '')}" for key in activation),
                    ],
                    env=ENV,
                    timeout=10,
                    check=False,
                )
                subprocess.run(
                    [
                        "systemctl",
                        "--user",
                        "unset-environment",
                        *(key for key in activation if key not in os.environ),
                    ],
                    env=ENV,
                    timeout=10,
                    check=False,
                )
            except (OSError, subprocess.SubprocessError) as error:
                print(f"Could not restore the activation environment: {error}", file=sys.stderr)


def terminate(*_):
    raise SystemExit(0)


def main():
    if len(sys.argv) == 2 and sys.argv[1] in ("start", "stop"):
        try:
            with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as client:
                client.sendto(sys.argv[1].encode(), str(COMMAND))
        except OSError as error:
            raise SystemExit(
                f"Could not reach the Ghost session supervisor: {error.strerror}"
            ) from error
        return
    if len(sys.argv) != 1:
        raise SystemExit("Usage: ghost-session [start|stop]")
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    # Match Sway's PR_SET_DUMPABLE setting while holding the private endpoints.
    if ctypes.CDLL(None, use_errno=True).prctl(PR_SET_DUMPABLE, 0, 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), "Could not protect the session supervisor")
    signal.signal(signal.SIGTERM, terminate)
    state = Path(ENV.get("XDG_STATE_HOME", HOME / ".local/state")) / "ghost-session"
    state.mkdir(mode=0o700, parents=True, exist_ok=True)
    with (RUNTIME / "ghost-session.lock").open("w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        with (state / "session.log").open("a", buffering=1) as log:
            os.dup2(log.fileno(), 1)
            os.dup2(log.fileno(), 2)
            sys.stdout.reconfigure(line_buffering=True)
            with tempfile.TemporaryDirectory(prefix="ghost-session-", dir=RUNTIME) as directory:
                launch(Path(directory))


if __name__ == "__main__":
    main()
