import { describe, expect, it } from "vitest";

import { insideSafe, layoutOf, MAX_SHARE, PLACEMENTS, type LayoutInput, type Placement, type Rect } from "../src/floating/layout";

const MONITORS: readonly [name: string, w: number, h: number][] = [
  ["1920×1080", 1920, 1080],
  ["1280×720 laptop", 1280, 720],
  ["portrait 1080×1920", 1080, 1920],
  ["4K at scale 1", 3840, 2160],
  ["small 1024×600", 1024, 600],
];

// Unique sides per placement: centre ignores side, while beside and corner treat null as right.
const UNIQUE_SIDES: Record<Placement, readonly LayoutInput["side"][]> = {
  beside: ["left", "right"],
  centre: [null],
  corner: ["left", "right"],
};

// Sample zero, one, several and the maximum number of places. A question or
// approval card replaces the places and captions in FloatingRoom.
const REACHABLE_STATES: readonly Pick<LayoutInput, "places" | "card" | "captions">[] = [
  ...[0, 1, 3, 6].flatMap((places) => [
    { places, card: false, captions: false },
    { places, card: false, captions: true },
  ]),
  { places: 0, card: true, captions: false },
];

function assertLayout(input: LayoutInput): void {
  const { w, h, places, placement, card, captions } = input;
  const layout = layoutOf(input);
  const context = JSON.stringify(input);
  const check = (box: Rect, name: string) => expect(insideSafe(box, w, h), `${name} outside the safe area for ${context}`).toBe(true);
  check(layout.bounds, "Bounds");
  const { core, wisp, label } = layout;
  check({ x: core[0] - wisp / 2, y: core[1] - wisp / 2, w: wisp, h: wisp }, "Wisp");
  expect(layout.places, context).toHaveLength(places);
  layout.places.forEach(([x, y], i) => check({ x: x - label.w / 2, y: y - label.h / 2, ...label }, `Place ${i}`));
  expect(Boolean(layout.card), context).toBe(card);
  expect(Boolean(layout.captions), context).toBe(captions);
  if (layout.card) check(layout.card, "Card");
  if (layout.captions) check(layout.captions, "Captions");
  expect(layout.share, context).toBeLessThanOrEqual(MAX_SHARE[placement]);
}

describe("the layout rule", () => {
  for (const [monitor, w, h] of MONITORS) {
    for (const placement of PLACEMENTS) {
      for (const side of UNIQUE_SIDES[placement]) {
        it(`${monitor} ${placement} ${side ?? ""} stays within the safe area and share`, () => {
          for (const state of REACHABLE_STATES) assertLayout({ w, h, placement, side, ...state });
        });
      }
    }
  }

  it("ignores side for centre and defaults to the right elsewhere", () => {
    for (const placement of PLACEMENTS) {
      const at = (side: LayoutInput["side"]) => layoutOf({ w: 1920, h: 1080, places: 3, card: false, captions: true, placement, side });
      const right = at("right");
      for (const side of [null, "centre"] as const) expect(at(side), placement).toEqual(right);
      if (placement === "centre") expect(at("left")).toEqual(right);
      else expect(at("left").core[0], placement).toBeLessThan(right.core[0]);
    }
  });

  it("keeps beside and the corner on the side away from the work", () => {
    const right = layoutOf({ w: 1920, h: 1080, placement: "beside", side: "right", places: 3, card: false, captions: false });
    const left = layoutOf({ w: 1920, h: 1080, placement: "beside", side: "left", places: 3, card: false, captions: false });
    expect(right.core[0]).toBeGreaterThan(1920 * 0.7);
    expect(left.core[0]).toBeLessThan(1920 * 0.3);
    // The places fan toward the middle of the screen.
    for (const p of right.places) expect(p[0]).toBeLessThanOrEqual(right.core[0]);
    const corner = layoutOf({ w: 1920, h: 1080, placement: "corner", side: null, places: 0, card: false, captions: false });
    expect(corner.core[0]).toBeGreaterThan(1920 * 0.8);
    expect(corner.core[1]).toBeGreaterThan(1080 * 0.6);
  });

  it("does not grow with what is said: a card and captions are fixed boxes", () => {
    const screen = { w: 1920, h: 1080, placement: "centre", side: null, places: 0 } as const;
    expect(layoutOf({ ...screen, card: true, captions: false }).card!.w).toBeLessThanOrEqual(640);
    expect(layoutOf({ ...screen, card: false, captions: true }).captions!.h).toBeLessThanOrEqual(80);
  });
});
