/**
 * Ghost on stage, the separate `stage.html` window for showing Ghost to people, is removed
 * (ADR 0081, docs/design/ghost-voice-refactor.md C4). The floating surface and its speech
 * bubble stay.
 */
import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

import { ROUTES, resolve } from "../src/app/routes";
import { MOVED } from "../src/screens/settings/moved";

const here = (p: string) => fileURLToPath(new URL(`../${p}`, import.meta.url));

describe("Ghost on stage is gone", () => {
  it("removes the stage entry files while keeping the floating page", () => {
    for (const p of ["stage.html", "src/floating/stage.tsx", "src-tauri/src/floating/stage.rs"]) {
      expect(existsSync(here(p)), p).toBe(false);
    }
    expect(existsSync(here("floating.html")), "floating.html").toBe(true);
  });

  it("exposes no stage route or Settings entry", () => {
    expect(ROUTES.some((r) => /stage/i.test(r.id))).toBe(false);
    expect(resolve("/stage")).toBeNull();
    expect(MOVED.some((x) => /stage/i.test(x.control) || /stage/i.test(x.where))).toBe(false);
  });
});
