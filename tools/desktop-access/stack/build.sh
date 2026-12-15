#!/bin/bash
set -eu
p=$(realpath "$1")
for protocol in pointer keyboard; do
    wayland-scanner client-header "$p/$protocol.xml" "$p/$protocol.h"
    wayland-scanner private-code "$p/$protocol.xml" "$p/$protocol.c"
done
cc -Wall -shared -fPIC -I"$p" pointer.c "$p/pointer.c" "$p/keyboard.c" \
    -lwayland-client -lxkbcommon -o "$p/pointer.so"
cc -Wall -shared -fPIC -I"$p/usr/include/wlroots-0.19" -I/usr/include/pixman-1 \
    hook.c -o "$p/hook.so"
cc -Wall -shared -fPIC x.c -o "$p/x.so" -lX11 -lXtst -lXi -lXfixes -lXdamage -lXcomposite
cc -Wall -shared -fPIC spa.c $(pkg-config --cflags --libs libpipewire-0.3) -o "$p/spa.so"
