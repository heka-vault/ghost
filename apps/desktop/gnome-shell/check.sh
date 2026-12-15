#!/usr/bin/env bash
# Exercise the actual GJS extension and D-Bus interface with two stub Shell imports.
set -euo pipefail
cd "$(dirname "$0")"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
cat >"$tmp/stubs.xml" <<'XML'
<gresources>
  <gresource prefix="/org/gnome/shell">
    <file alias="ui/main.js">stub.js</file>
    <file alias="extensions/extension.js">stub.js</file>
  </gresource>
</gresources>
XML
echo 'export const inputMethod = global.inputMethod; export class Extension {}' >"$tmp/stub.js"
glib-compile-resources --sourcedir="$tmp" --target="$tmp/stubs.gresource" "$tmp/stubs.xml"
# Avoid starting desktop services such as GVfs in the user's runtime directory.
export GIO_USE_VFS=local HOME="$tmp" XDG_RUNTIME_DIR="$tmp"
unset DISPLAY WAYLAND_DISPLAY
dbus-run-session -- gjs -m check.js "$tmp/stubs.gresource"
