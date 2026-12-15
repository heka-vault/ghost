/** The anchor is relative to this monitor's work area. Keep Wisp by the
 * insertion point, with room for three lines to grow away from the cursor. */
export function bubblePosition(w: number, h: number, anchor: [number, number] | null) {
  const margin = 12;
  const width = Math.max(0, Math.min(416, w - margin * 2));
  const [x, y] = anchor ?? [w / 2, h - 16];
  const right = x > w / 2;
  const left = anchor ? Math.max(margin, Math.min(w - width - margin, x - (right ? width - 23 : 23))) : (w - width) / 2;
  const above = y + 154 > h;
  const space = Math.max(margin, Math.min(h - 130, above ? h - y + 36 : y + 12));
  return { right, above, style: { width, left, ...(above ? { bottom: space } : { top: space }) } };
}
