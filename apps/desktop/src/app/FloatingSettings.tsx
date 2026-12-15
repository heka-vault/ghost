/**
 * Settings › General, Where Ghost appears (ADR 0059): whether Ghost floats over your work or
 * stays in this window, plus the shared speech bubble switch (dictation previews and Ghost’s
 * spoken replies near the caret or pointer, independent of the larger floating room). Kept
 * beside this window, not in Ghost's settings: the floating choices are the shell's
 * (`floating.json`), since the shell starts the surface before any window opens, and take
 * effect at once, so these are switches, not part of the page's draft. Captions are a choice
 * inside the floating room.
 */
import { Card, Disclosure, ListRow, Notice, SegmentedControl, Select, Switch } from "../ui";
import { bubbleEnabled, type FloatingCaptions, type FloatingPlacement, type FloatingSettings as FloatingSettingsData, type FloatingStatus, prefOf, prefValue, useFloating, type WhileShared } from "./floating";

/**
 * The section's body: the floating room choice, Show speech bubble, and the floating options
 * (monitor, placement, captions, while shared) behind “Floating options…” (the flow review,
 * 2026-11-14: General is about ten controls). `optionsOpen` opens them, for an old link to them.
 */
export function FloatingRoomSettings({ optionsOpen = false }: { optionsOpen?: boolean }) {
  const { status, set, error } = useFloating();
  if (!status) return null;
  return <FloatingSettingsView status={status} set={set} error={error} optionsOpen={optionsOpen} />;
}

/** Where Ghost appears: floating room, speech bubble, and their shared screen-sharing options. */
export function FloatingSettingsView({
  status,
  set,
  error,
  optionsOpen = false,
}: {
  status: FloatingStatus;
  set: (settings: FloatingSettingsData) => Promise<void> | void;
  error: string | null;
  optionsOpen?: boolean;
}) {
  const refused = status.support.kind === "no" ? status.support.why : null;
  const on = status.settings.on && !refused;
  const bubble = bubbleEnabled(status.settings) && !refused;
  const surfaceOn = on || bubble;
  const options = [
    { value: "other", label: "The other monitor" },
    ...status.monitors.map((m) => ({ value: `named:${m.name}`, label: `This monitor: ${m.name}${m.primary ? " (primary)" : ""}` })),
    { value: "here", label: "Where I am" },
  ];
  const value = prefValue(status.settings.monitor);
  if (!options.some((o) => o.value === value)) options.splice(1, 0, { value, label: `${value.slice(6)} (not connected)` });
  const offSwitches = on && bubble ? "Float over the desktop and Show speech bubble" : on ? "Float over the desktop" : "Show speech bubble";
  return (
    <>
      <Card list>
        <ListRow
          title={refused ? "In this window" : on ? "Over your work" : "In this window"}
          description={
            refused ??
            (on
              ? "Ghost comes forward over your desktop, with no window around it, and goes back to a thin line when you’re done. It never takes your keyboard."
              : "The large floating view is off. You can still use the speech bubble.")
          }
          trailing={
            <SegmentedControl
              aria-label="Where Ghost appears"
              value={on ? "float" : "window"}
              onChange={(v: string) => void set({ ...status.settings, on: v === "float" })}
              options={[
                { value: "float", label: "Over your work", disabled: !!refused },
                { value: "window", label: "In the window" },
              ]}
            />
          }
        />
        <ListRow
          title="Show speech bubble"
          description={
            refused
              ? "A compact, click-through balloon near your caret or pointer for dictation previews and Ghost’s spoken replies. Unavailable on this desktop because Ghost needs X11 or XWayland."
              : "See dictation previews and Ghost’s spoken replies near your cursor. The bubble lets clicks through and stays briefly after Ghost finishes speaking."
          }
          trailing={
            <Switch
              aria-label="Show speech bubble"
              checked={bubble}
              disabled={!!refused}
              onChange={(checked: boolean) => void set({ ...status.settings, bubble: checked })}
            />
          }
        />
        {surfaceOn && (
          <div className="float-options">
            <Disclosure summary="Floating options…" defaultOpen={optionsOpen}>
              <div className="float-options__rows">
                {on && (
                  <>
                    <ListRow
                      title="Ghost appears on"
                      description={
                        status.helper
                          ? "Ghost knows which monitor you’re working on."
                          : status.monitors.length > 1
                            ? "Without Ghost’s GNOME helper, Ghost can’t see which monitor you’re working on, so “the other monitor” is the one that isn’t primary. Ghost’s help on floating says how to add the helper."
                            : "With one monitor, Ghost comes forward on the side away from your work when it can tell where that is."
                      }
                      trailing={<Select size="sm" className="float-select" aria-label="Ghost appears on" value={value} options={options} onChange={(e) => void set({ ...status.settings, monitor: prefOf(e.target.value) })} />}
                    />
                    <ListRow
                      title="Where on the screen"
                      description="Beside your work is a column at the edge away from what you’re doing; the corner is the smallest; the centre is the whole stage."
                      trailing={
                        <Select
                          size="sm"
                          className="float-select"
                          aria-label="Where on the screen"
                          value={status.settings.placement ?? "beside"}
                          options={[
                            { value: "beside", label: "Beside your work" },
                            { value: "corner", label: "In the corner" },
                            { value: "centre", label: "In the centre" },
                          ]}
                          onChange={(e) => void set({ ...status.settings, placement: e.target.value as FloatingPlacement })}
                        />
                      }
                    />
                    <ListRow
                      title="Captions"
                      description="Writes Ghost’s spoken words under it in the floating room. “When the sound is off” means muted or too quiet to hear."
                      trailing={
                        <Select
                          size="sm"
                          className="float-select"
                          aria-label="Captions"
                          value={status.settings.captions ?? "off"}
                          options={[
                            { value: "off", label: "Off" },
                            { value: "muted", label: "When the sound is off" },
                            { value: "always", label: "Always" },
                          ]}
                          onChange={(e) => void set({ ...status.settings, captions: e.target.value as FloatingCaptions })}
                        />
                      }
                    />
                  </>
                )}
                <ListRow
                  title="While my screen is shared"
                  description="Viewers of your whole screen can see both the speech bubble and the large view when you choose Show Ghost. GNOME can also report sharing when Ghost only has keyboard access."
                  trailing={
                    <Select
                      size="sm"
                      className="float-select"
                      aria-label="While my screen is shared"
                      value={status.settings.while_shared ?? "show"}
                      options={[
                        { value: "hide", label: "Hide Ghost" },
                        { value: "show", label: "Show Ghost" },
                        { value: "ask", label: "Ask each time" },
                      ]}
                      onChange={(e) => void set({ ...status.settings, while_shared: e.target.value as WhileShared })}
                    />
                  }
                />
              </div>
            </Disclosure>
          </div>
        )}
      </Card>
      {surfaceOn && status.capture === "yes" && (
        <Notice tone="info" title="GNOME reports screen or input access">
          {status.sharing === "shown"
            ? "Anyone viewing your whole screen can see Ghost. To hide it, untick Show Ghost in this share in the tray."
            : status.sharing === "asking"
              ? "Choose Show or Hide on the desktop."
              : "Ghost stays hidden over your desktop until access ends. To show it over your work, tick Show Ghost in this share in the tray."}
        </Notice>
      )}
      {surfaceOn && status.capture === "unknown" && (
        <Notice tone="warn" title="This desktop doesn’t say when the screen is shared">
          Turn {offSwitches} off from the tray before you share your screen, or Ghost may show in it.
        </Notice>
      )}
      {error && <Notice tone="danger">{error}</Notice>}
    </>
  );
}
