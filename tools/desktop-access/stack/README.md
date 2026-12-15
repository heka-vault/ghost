# Private display lab

Run from this directory on Ubuntu 26.04 amd64. No installed extension,
real profile, service, microphone or physical display is needed. The
launcher starts a fresh bus and sets a new HOME and runtime directory for
each trial. Never invoke the child, extension, guest or interposer directly.
Use an unprivileged account and the system Python, with assertions enabled.

The host used for the measurements already had Xvfb, Xauth, Mutter, Shell,
GTK3/4 GI, GStreamer GI with PipeWire and videoconvert, PipeWire,
WirePlumber, GCC, pkg-config, Wayland scanner and development headers for
Wayland, xkbcommon, pixman, PipeWire, X11, XTest, Xi, XFixes, XComposite
and XDamage. Chrome stable was in /opt/google/chrome. Use trusted local
unpacked Electron distributions. The throwaway Electron process runs
with --no-sandbox, a static data URL and request blocking, as in the
existing composer lab. Never load external content. Chrome uses the
debugging pipe for fixture creation and the oracle only. No debugging
port is opened.

Example temporary prefix, with two existing cached Electron archives.
Package downloads are extracted without installation. Verify the XML
hashes before generating code. If upstream changes, inspect the diff
and pin the matching version first.

```bash
set -eu
p=$(mktemp -d)
trap 'rm -rf "$p"' EXIT
(
    cd "$p"
    apt download sway libwlroots-0.19 libwlroots-0.19-dev libseat1 libliftoff0 \
        libxcb-ewmh2 libxcb-errors0 grim wtype wlrctl openbox libobrender32 \
        libobt2 xdotool libxdo3 xterm libutempter0 gir1.2-gtklayershell-0.1 \
        libgtk-layer-shell0 libei-dev libdrm-dev linux-image-$(uname -r)
    for archive in *.deb; do dpkg-deb -x "$archive" .; done
    unzip -q ~/.cache/electron/*/electron-v44.4.2-linux-x64.zip -d electron
    unzip -q ~/.cache/electron/*/electron-v41.3.0-linux-x64.zip -d electron41
    curl -fsSLo pointer.xml https://raw.githubusercontent.com/swaywm/wlr-protocols/master/unstable/wlr-virtual-pointer-unstable-v1.xml
    curl -fsSLo keyboard.xml https://raw.githubusercontent.com/swaywm/wlroots/master/protocol/virtual-keyboard-unstable-v1.xml
    sha256sum -c <<'HASH'
7ad7870003ecd592cae47dc19d277a609b7f18fd7b7be012623cf3225a7294f5  keyboard.xml
3ff6d540be0bc5228195bf072bde42117ea17945a5c2061add5d3cf97d6bb524  pointer.xml
HASH
)
bash build.sh "$p"
for stack in x sway hook mutter spa shell; do
    /usr/bin/python3 -IB lab.py "$p" "$stack"
done
C_INCLUDE_PATH="$p/usr/include/libei-1.0" /usr/bin/python3 -IB ../research/see.py
bash vm.sh "$p"
```

The optional VM requires KVM, QEMU, static BusyBox, cpio, zstd and the
matching readable vkms module. It boots an ephemeral initramfs without
a network adapter, host disks or device passthrough. Expect one vkms
resolution and 30 ns records. The launcher checks the record count because a
guest assertion failure can still end in a normal VM poweroff. No host kernel module
is loaded. The shell trial reports portal failures separately. A successful
lab exit means the GTK motion, releases and pasted field checks passed.
Check the direct append, overlay and metadata lines independently against
the [results](../../../docs/research/display-stack.md).
