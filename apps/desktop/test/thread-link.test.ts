import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import type { ThreadChoiceView, ThreadLinkChoicesView, ThreadLinkView } from "@ghost/client-ts";

import { SETTINGS_PAGES, SETTINGS_SUBPAGES, redirectFor, resolve, settingsPageOf } from "../src/app/routes";
import { MockDaemon } from "../src/design/mock/daemon";
import { composeFixtures } from "../src/design/mock/fixtures";
import { scenarioByName } from "../src/design/mock/scenarios";
import { ThreadLinkCard } from "../src/screens/settings/ThreadLink";
import { SECTION_PAGE, SECTION_TITLE, isSectionId, sectionDomId } from "../src/screens/settings/model";
import {
  INITIAL_THREAD_LINK_STATE,
  MAX_IDENTIFIER_BYTES,
  MAX_PROJECT_PATH_BYTES,
  UNLINKED_VIEW,
  choiceAction,
  choiceStatusLabel,
  linkSummary,
  parseProjectSelector,
  threadLinkReducer,
  threadTitle,
} from "../src/screens/settings/threadLink";

// settings/model.ts reads window.location.search at module load; Node has no window.
vi.hoisted(() => {
  const g = globalThis as { window?: unknown };
  g.window ??= { location: { search: "", hash: "" } };
});

const readyView: ThreadLinkView = {
  state: "ready",
  verified: true,
  link: {
    environment_id: "local",
    project_id: "proj-ghost",
    thread_id: "thr-voice",
    linked_at: "2026-12-14T20:00:00Z",
  },
  title: "Voice Refactor",
  problem: null,
};

const sampleChoices: ThreadLinkChoicesView = {
  environment_id: "local",
  project_id: "proj-ghost",
  choices: [
    {
      environment_id: "local",
      project_id: "proj-ghost",
      thread_id: "thr-voice",
      title: "Voice Refactor",
      status: "idle",
      read_only: false,
      linked: false,
      updated_at: "2026-12-14T20:00:00Z",
    },
    {
      environment_id: "local",
      project_id: "proj-ghost",
      thread_id: "thr-docs",
      title: "Docs cleanup",
      status: "waiting",
      read_only: false,
      linked: false,
      updated_at: "2026-12-14T18:30:00Z",
    },
    {
      environment_id: "local",
      project_id: "proj-ghost",
      thread_id: "thr-ro",
      title: "Release archive",
      status: "completed",
      read_only: true,
      linked: false,
      updated_at: null,
    },
  ],
};

describe("Settings › General › Linked T3 thread deep link and structure", () => {
  it("resolves /settings/general/thread-link inside General without adding new pages or nav", () => {
    const resolved = resolve("/settings/general/thread-link");
    expect(resolved?.route.id).toBe("settings");
    expect(resolved?.params).toEqual({ page: "general", section: "thread-link" });
    expect(redirectFor("/settings/general/thread-link")).toBeNull();
    expect(settingsPageOf("/settings/general/thread-link")?.id).toBe("general");
    expect(isSectionId("thread-link")).toBe(true);
    expect(SECTION_PAGE["thread-link"]).toBe("general");
    expect(SECTION_TITLE["thread-link"]).toBe("Linked T3 thread");
    expect(sectionDomId("thread-link")).toBe("set-thread-link");
    // No new top-level settings page or subpage was added.
    expect(SETTINGS_PAGES.map((p) => p.id)).toEqual(["general", "model", "sound", "about"]);
    expect(SETTINGS_SUBPAGES.some((p) => p.id === "thread-link")).toBe(false);
  });
});

describe("parseProjectSelector", () => {
  it("accepts explicit absolute workspace paths and pasted T3 project IDs", () => {
    expect(parseProjectSelector("  /home/operator/projects/ghost  ")).toEqual({
      ok: true,
      kind: "path",
      value: "/home/operator/projects/ghost",
      request: { project_path: "/home/operator/projects/ghost" },
    });
    expect(parseProjectSelector("/home/operator/My Projects/ghost")).toEqual({
      ok: true,
      kind: "path",
      value: "/home/operator/My Projects/ghost",
      request: { project_path: "/home/operator/My Projects/ghost" },
    });
    expect(parseProjectSelector("  proj-ghost_01  ")).toEqual({
      ok: true,
      kind: "id",
      value: "proj-ghost_01",
      request: { project_id: "proj-ghost_01" },
    });
  });

  it("rejects empty, tilde, relative, flag-like, control-char, and oversized values", () => {
    expect(parseProjectSelector("   ").ok).toBe(false);
    expect(parseProjectSelector("~/projects/ghost")).toMatchObject({ ok: false });
    expect(parseProjectSelector("./ghost").ok).toBe(false);
    expect(parseProjectSelector("../ghost").ok).toBe(false);
    expect(parseProjectSelector("projects/ghost").ok).toBe(false);
    expect(parseProjectSelector("projects\\ghost").ok).toBe(false);
    expect(parseProjectSelector("-flag").ok).toBe(false);
    expect(parseProjectSelector("proj with space").ok).toBe(false);
    expect(parseProjectSelector("/tmp/bad\npath").ok).toBe(false);
    expect(parseProjectSelector("a".repeat(MAX_IDENTIFIER_BYTES + 1)).ok).toBe(false);
    expect(parseProjectSelector("/" + "a".repeat(MAX_PROJECT_PATH_BYTES)).ok).toBe(false);
  });
});

describe("linkSummary and choiceAction", () => {
  it("summarizes every verification state clearly and keeps non-unlinked states unlinkable", () => {
    const unlinked = linkSummary(UNLINKED_VIEW);
    expect(unlinked.badgeLabel).toBe("Not linked");
    expect(unlinked.canUnlink).toBe(false);
    expect(unlinked.canBrowseLinkedProject).toBe(false);

    const ready = linkSummary(readyView);
    expect(ready.badgeLabel).toBe("Verified");
    expect(ready.badgeTone).toBe("ok");
    expect(ready.headline).toBe("Voice Refactor");
    expect(ready.canUnlink).toBe(true);
    expect(ready.canBrowseLinkedProject).toBe(true);
    // Does not promise voice routing is already active by default.
    expect(ready.description.toLowerCase()).not.toContain("voice commands go");

    const ro = linkSummary({ ...readyView, state: "read_only", problem: "Read-only." });
    expect(ro.badgeLabel).toBe("Read-only");
    expect(ro.problem).toBe("Read-only.");
    expect(ro.canUnlink).toBe(true);

    const archived = linkSummary({ ...readyView, state: "archived", problem: "Archived." });
    expect(archived.badgeLabel).toBe("Archived");
    expect(archived.canUnlink).toBe(true);

    const brokenCorrupt = linkSummary({
      state: "broken",
      verified: false,
      link: null,
      title: null,
      problem: "The saved thread link file is invalid.",
    });
    expect(brokenCorrupt.badgeLabel).toBe("Broken");
    expect(brokenCorrupt.badgeTone).toBe("danger");
    expect(brokenCorrupt.canUnlink).toBe(true);
    expect(brokenCorrupt.canBrowseLinkedProject).toBe(false);

    const unreachable = linkSummary({
      state: "unreachable",
      verified: false,
      link: readyView.link,
      title: null,
      problem: "T3 Code is not running.",
    });
    expect(unreachable.badgeLabel).toBe("Unreachable");
    expect(unreachable.canUnlink).toBe(true);
    expect(unreachable.canBrowseLinkedProject).toBe(true);
  });

  it("distinguishes Link, Switch, Linked, and Read-only choices without auto-selecting", () => {
    const [voice, docs, ro] = sampleChoices.choices;
    expect(choiceAction(voice, UNLINKED_VIEW)).toEqual({ isLinked: false, selectable: true, label: "Link" });
    expect(choiceAction(voice, readyView)).toEqual({ isLinked: true, selectable: false, label: "Linked" });
    expect(choiceAction(docs, readyView)).toEqual({ isLinked: false, selectable: true, label: "Switch" });
    expect(choiceAction(ro, UNLINKED_VIEW)).toEqual({ isLinked: false, selectable: false, label: "Read-only" });
    expect(threadTitle("   ")).toBe("Untitled thread");
    expect(choiceStatusLabel("waiting")).toBe("Waiting for input");
  });
});

describe("threadLinkReducer invariants", () => {
  it.each(["project_changed", "choices_start"] as const)("clears old choices and keeps the linked destination on %s", (type) => {
    const loaded = { ...INITIAL_THREAD_LINK_STATE, view: readyView, choices: sampleChoices };
    const next = threadLinkReducer(loaded, { type });
    expect(next.choices).toBeNull();
    expect(next.view).toEqual(readyView);
    expect(next.choicesLoading).toBe(type === "choices_start");
  });

  it("never auto-selects when choices load (even with a single choice) and keeps selection on errors", () => {
    let s = threadLinkReducer(INITIAL_THREAD_LINK_STATE, { type: "load_ok", view: UNLINKED_VIEW });
    const singleChoice: ThreadLinkChoicesView = {
      environment_id: "local",
      project_id: "proj-ghost",
      choices: [sampleChoices.choices[0]],
    };
    s = threadLinkReducer(s, { type: "choices_ok", choices: singleChoice });
    // Loading one thread must NOT auto-link it.
    expect(s.view).toEqual(UNLINKED_VIEW);
    expect(s.choices?.choices[0].linked).toBe(false);

    // Explicit link updates view and reconciles choice flags.
    s = threadLinkReducer(s, { type: "link_start", threadId: "thr-voice" });
    s = threadLinkReducer(s, { type: "link_ok", view: readyView });
    expect(s.view).toEqual(readyView);
    expect(s.choices?.choices[0].linked).toBe(true);

    // Any error (refresh, choices, switch, unlink) preserves the current verified selection.
    s = threadLinkReducer(s, { type: "load_err", error: "Daemon offline" });
    expect(s.view).toEqual(readyView);
    expect(s.loadError).toBe("Daemon offline");

    s = threadLinkReducer(s, { type: "choices_err", error: "T3 project not found." });
    expect(s.view).toEqual(readyView);
    expect(s.choicesError).toBe("T3 project not found.");
    expect(s.choices).toBeNull();
    s = threadLinkReducer(s, { type: "choices_ok", choices: singleChoice });

    s = threadLinkReducer(s, { type: "link_start", threadId: "thr-ro" });
    s = threadLinkReducer(s, { type: "link_err", error: "That thread is read-only and cannot be linked." });
    expect(s.view).toEqual(readyView);
    expect(s.actionError).toContain("read-only");

    s = threadLinkReducer(s, { type: "unlink_start" });
    s = threadLinkReducer(s, { type: "unlink_err", error: "Failed to remove thread link." });
    expect(s.view).toEqual(readyView);
    expect(s.actionError).toContain("Failed to remove");

    // Explicit unlink clears view and reconciles choice flags.
    s = threadLinkReducer(s, { type: "unlink_ok" });
    expect(s.view).toEqual(UNLINKED_VIEW);
    expect(s.choices?.choices[0].linked).toBe(false);
  });
});

describe("ThreadLinkCard accessible markup", () => {
  const noop = () => {};

  it("renders unlinked state with explicit workspace path input and no Unlink button", () => {
    const html = renderToStaticMarkup(
      createElement(ThreadLinkCard, {
        state: { ...INITIAL_THREAD_LINK_STATE, view: UNLINKED_VIEW },
        online: true,
        projectInput: "",
        inputError: null,
        onProjectInputChange: noop,
        onRefresh: noop,
        onSubmitProject: noop,
        onBrowseLinkedProject: noop,
        onSelectChoice: noop,
        onUnlink: noop,
        onDismissActionError: noop,
      }),
    );
    expect(html).toContain('id="set-thread-link"');
    expect(html).toContain("Linked T3 thread");
    expect(html).toContain("Not linked");
    expect(html).toContain("Project folder or ID");
    expect(html).toContain('placeholder="/home/you/projects/my-app"');
    expect(html).toContain("Load threads");
    expect(html).not.toContain(">Unlink<");
  });

  it("renders verified destination, accessible thread choices, and error notices while keeping selection", () => {
    const html = renderToStaticMarkup(
      createElement(ThreadLinkCard, {
        state: {
          ...INITIAL_THREAD_LINK_STATE,
          view: readyView,
          choices: {
            ...sampleChoices,
            choices: sampleChoices.choices.map((c: ThreadChoiceView) => ({
              ...c,
              linked: c.thread_id === "thr-voice",
            })),
          },
          actionError: "That thread is read-only and cannot be linked.",
        },
        online: true,
        projectInput: "/home/operator/projects/ghost",
        inputError: null,
        onProjectInputChange: noop,
        onRefresh: noop,
        onSubmitProject: noop,
        onBrowseLinkedProject: noop,
        onSelectChoice: noop,
        onUnlink: noop,
        onDismissActionError: noop,
      }),
    );
    expect(html).toContain("Voice Refactor");
    expect(html).toContain("Verified");
    expect(html).toContain('href="#/settings/developer/experimental"');
    expect(html).toContain("Commands to T3 Code");
    expect(html).toContain("Destination details");
    expect(html).toContain("List threads in linked project");
    expect(html).toContain(">Unlink<");
    expect(html).toContain('aria-label="T3 Code threads"');
    expect(html).toContain('aria-label="Switch to Docs cleanup"');
    expect(html).toContain("Read-only");
    expect(html).toContain("That thread is read-only and cannot be linked.");
  });
});

describe("MockDaemon thread-link handler (fake-only)", () => {
  it("starts unlinked, validates selectors, links, rejects read-only without losing selection, and unlinks", async () => {
    const s = scenarioByName("passive");
    const d = new MockDaemon(s, composeFixtures(s), {});
    try {
      const initial = (await d.handle("GET", "/thread-link", new URLSearchParams(), null)) as ThreadLinkView;
      expect(initial.state).toBe("unlinked");
      expect(initial.link).toBeNull();

      await expect(d.handle("POST", "/thread-link/choices", new URLSearchParams(), {})).rejects.toMatchObject({ status: 422 });
      await expect(
        d.handle("POST", "/thread-link/choices", new URLSearchParams(), { project_path: "./relative" }),
      ).rejects.toMatchObject({ status: 422 });
      await expect(
        d.handle("POST", "/thread-link/choices", new URLSearchParams(), { project_path: "/nonexistent" }),
      ).rejects.toMatchObject({ status: 404 });

      const listed = (await d.handle("POST", "/thread-link/choices", new URLSearchParams(), {
        project_path: "/home/operator/projects/ghost",
      })) as ThreadLinkChoicesView;
      expect(listed.project_id).toBe("proj-ghost");
      expect(listed.choices.length).toBeGreaterThanOrEqual(2);
      expect(listed.choices.every((c) => c.linked === false)).toBe(true);

      const linked = (await d.handle("PUT", "/thread-link", new URLSearchParams(), {
        project_id: "proj-ghost",
        thread_id: "thr-voice-refactor",
      })) as ThreadLinkView;
      expect(linked.state).toBe("ready");
      expect(linked.verified).toBe(true);
      expect(linked.title).toBe("Voice refactor");
      const switches = (await d.handle("GET", "/developer/switches", new URLSearchParams(), null)) as import("@ghost/client-ts").SwitchesView;
      expect(switches.switches.find((s) => s.name === "GHOST_COMMANDS")).toMatchObject({
        default: "ghost",
        choices: ["ghost", "t3"],
        source: "default",
      });

      // Attempting to link a read-only thread fails with 409 and keeps the previous link intact.
      await expect(
        d.handle("PUT", "/thread-link", new URLSearchParams(), {
          project_id: "proj-ghost",
          thread_id: "thr-release-archive",
        }),
      ).rejects.toMatchObject({ status: 409 });

      const stillLinked = (await d.handle("GET", "/thread-link", new URLSearchParams(), null)) as ThreadLinkView;
      expect(stillLinked.link?.thread_id).toBe("thr-voice-refactor");

      const removed = (await d.handle("DELETE", "/thread-link", new URLSearchParams(), null)) as { removed: boolean };
      expect(removed).toEqual({ removed: true });
      const removedAgain = (await d.handle("DELETE", "/thread-link", new URLSearchParams(), null)) as { removed: boolean };
      expect(removedAgain).toEqual({ removed: false });
    } finally {
      d.dispose();
    }
  });
});
