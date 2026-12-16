# Dracula

The defaults are `GHOST_THEME=dracula` and `GHOST_BASE=swayfx`. Run
[activation](../../session.d/activate) with an empty dedicated
`XDG_CONFIG_HOME`. For square corners set `GHOST_BASE=sway`. Activation
remembers the theme for that directory. Use a separate directory for
the optional `GHOST_THEME=classic`. Keep the variables from activation
in the supervisor and its children. Nothing writes to the login profile.
To add another theme, put its executable `prepare` next to this one's,
operating on the fresh classic tree. The shell and overlay currently
recognise Dracula explicitly.

The [official OSS palette](https://github.com/dracula/dracula-theme#color-palette-oss)
matches the eleven requested colours. The panel uses the port's named
colours with Ghost's modules. Fuzzel is more opaque for legibility.
Mako uses foreground for body text in place of the port's low-contrast
current-line colour, and the supported critical urgency. Foot uses the
port's dark terminal colours with 90% background opacity. Sway, effects,
lock settings, the GTK 4 palette and marks are local. The solid background is a colour
argument to swaybg and needs no image licence.

| Source | What ships | Licence |
|---|---|---|
| [Waybar](https://github.com/dracula/waybar/tree/359e71bdd3935df849801ca0d8533765e8779d8a) | Adapted colours | [MIT](LICENSE.waybar) |
| [Fuzzel](https://github.com/dracula/fuzzel/tree/0a17de1c24b2bf7d2577424c8ee763a6867177ec) | Adapted colours | [MIT](LICENSE.fuzzel) |
| [Mako](https://github.com/dracula/mako/tree/80caf30d59f8017e306519ca33609be75a86ebaf) | Adapted urgency colours | [MIT](LICENSE.mako) |
| [Foot](https://github.com/dracula/foot/tree/3a9b7d6d1ec35e738caed094dd67003ecdcbf14d) | Dark ANSI table | [MIT](LICENSE.foot) |
| [GTK](https://github.com/dracula/gtk/tree/71640b9456110f3bac2130d0b387a3154a9fb4d2) | GTK 3.20, Kvantum, cursor via verified archive | GPL-3.0, licence copied with theme |
| [Yaru](https://github.com/ubuntu/yaru) | Purple dark icons by system theme name | CC-BY-SA-4.0 for icons per Ubuntu copyright, no icons copied |

No official dracula/sway or dracula/swaywm repository resolved. The
official i3 port targets i3. For offline staging set `DRACULA_ARCHIVE`
to the codeload archive of the exact GTK revision above. The [stager](prepare)
checks the same SHA-256 online and offline. Redistributors of the GTK
assets should retain that source archive and GPL notice. The upstream
cursor and Kvantum files are part of the same tree.

WCAG relative luminance ratios against #282a36 are 13.36 for badge
text, 10.29 for its cyan ring, 5.97 for pink arrows, 12.74 for the
yellow highlight border and 10.38 for the green pointer against its dark
outline. Focused title and selected launcher text on #44475a give 8.59.
Comment blue is reserved for trim and terminal bright black. Circles and arrows use a dark outline. Underlying
app colours vary, so the translucent wash can disappear over matching content. The observation indicator and lab MARK
retain their exact diagnostic RGB values.
