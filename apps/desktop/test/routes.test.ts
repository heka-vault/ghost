import { describe, expect, it } from "vitest";

import { ROUTES, redirectFor, resolve } from "../src/app/routes";

describe("the Hearing test's tabs", () => {
  it("opens every tab by its address, Wake takes included", () => {
    for (const tab of ["sessions", "runs", "plan", "wake"]) expect(resolve(`/hear/${tab}`)?.route.id, tab).toBe("hear");
    expect(resolve("/hear/wake/x")).toBeNull();
  });
});

describe("addresses that moved on 2026-11-14", () => {
  it("lands On its own, Watching, its old sections and the departments on Ghost's conversation (ADR 0079)", () => {
    for (const old of ["/on-its-own", "/watching", "/watching/schedules", "/departments", "/departments/legal", "/departments/legal/watches"]) {
      expect(redirectFor(old), old).toBe("/");
      expect(resolve(old)?.route.id, old).toBe("session");
    }
  });
  it("keeps the Hearing test at its own address, off the rail", () => {
    expect(resolve("/hear")?.route.id).toBe("hear");
    expect(resolve("/hear/wake")?.route.id).toBe("hear");
    expect(ROUTES.find((r) => r.id === "hear")?.nav).toBeUndefined();
  });
  it("has Apps and Settings on the rail, and Ghost's conversation as home (ADR 0079)", () => {
    expect(ROUTES.filter((r) => r.nav && r.nav.group !== "prototype").map((r) => r.nav!.label)).toEqual(["Apps", "Settings"]);
    expect(resolve("/")?.route.id).toBe("session");
    expect(redirectFor("/session")).toBe("/");
    expect(ROUTES.some((r) => r.id === "today" || r.id === "watching")).toBe(false);
  });
});
