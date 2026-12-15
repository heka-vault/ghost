#!/usr/bin/env bash
# Exercise the actual GJS extension and D-Bus interface with stub Shell imports.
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
cat >"$tmp/stub.js" <<'JS'
export const {inputMethod, layoutManager, activateWindow, overview, sessionMode, uiGroup} = global;
export class Extension {}
JS
# GJS outside Shell lacks the compositor's private GI namespaces.
mkdir "$tmp/ghost-desktop@heka.dev"
sed -e "s|import Meta from 'gi://Meta';|const {Meta} = global;|" \
    -e "s|import Shell from 'gi://Shell';|const {Shell} = global;|" \
    ghost-desktop@heka.dev/extension.js >"$tmp/ghost-desktop@heka.dev/extension.js"
sed -e "s|import Clutter from 'gi://Clutter';|const {Clutter} = global;|" \
    -e "s|import St from 'gi://St';|const {St} = global;|" \
    ghost-desktop@heka.dev/overlay.js >"$tmp/ghost-desktop@heka.dev/overlay.js"
cp check.js "$tmp/"
glib-compile-resources --sourcedir="$tmp" --target="$tmp/stubs.gresource" "$tmp/stubs.xml"
# Avoid starting desktop services such as GVfs in the user's runtime directory.
export GIO_USE_VFS=local HOME="$tmp" XDG_RUNTIME_DIR="$tmp"
unset DISPLAY WAYLAND_DISPLAY
dbus-run-session -- gjs -m "$tmp/check.js" "$tmp/stubs.gresource"
