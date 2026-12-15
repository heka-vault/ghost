import { describe, expect, it } from "vitest";

import { ApiError, GhostClient, httpTransport, isEvent, type Transport } from "../src";

function fakeTransport(routes: Record<string, (body: string) => unknown>): Transport {
  // openapi-fetch hands fetch a Request object; read method and body from it.
  const fetchImpl: typeof fetch = async (input, init) => {
    const req = input instanceof Request ? input : new Request(String(input), init);
    const url = new URL(req.url);
    const key = `${req.method.toUpperCase()} ${url.pathname}`;
    const handler = routes[key];
    if (!handler) return new Response(JSON.stringify({ detail: "nope" }), { status: 404 });
    const body = handler(await req.text());
    return new Response(JSON.stringify(body), {
      status: 200,
      headers: { "content-type": "application/json" },
    });
  };
  return { baseUrl: "http://ghost", fetch: fetchImpl, events: { subscribe: () => () => {} } };
}

describe("GhostClient", () => {
  it("types the status response", async () => {
    const client = new GhostClient(
      fakeTransport({
        "GET /status": () => ({
          phase: "passive",
          session_id: null,
          models_ready: true,
          uptime_secs: 1,
          version: "t",
          api_version: "1",
          wake_mode: "file",
          apps: ["github"],
          pending: null,
        }),
      }),
    );
    const s = await client.status();
    expect(s.phase).toBe("passive");
    expect(s.apps).toEqual(["github"]);
  });

  it("lists apps, browses the catalog, connects and moves a permission (ADR 0034)", async () => {
    const sent: Record<string, string> = {};
    const app = {
      name: "github",
      title: "GitHub",
      kind: "local",
      state: "connected",
      actions: [{ name: "issue_write", description: "Change an issue.", reads: false, level: "allow", rule: "github.issue_write", conditional: false }],
      settings: ["GHOST_APP_GITHUB_TOKEN"],
    };
    const perms = { path: "/p", mode: "open", block: [], ask: [], quiet: [], allow: [] };
    const client = new GhostClient(
      fakeTransport({
        "GET /apps": () => [app],
        "GET /catalog": () => ({ entries: [{ name: "app.linear/linear", title: "Linear", description: "Issues.", version: "1", featured: true, options: [{ id: "remote-0", kind: "sign_in", label: "Sign in", settings: [] }], suggested_name: "linear", connected: [] }], total: 1, refreshing: false }),
        "POST /apps": (body) => {
          sent.connect = body;
          return { apps: [{ ...app, name: "linear", title: "Linear", kind: "sign_in", state: "connecting" }], sign_in_url: "https://linear.app/oauth" };
        },
        "PUT /permissions": (body) => {
          sent.permissions = body;
          return { ...perms, ask: ["github.issue_write"] };
        },
      }),
    );
    expect((await client.apps())[0].actions[0].level).toBe("allow");
    const page = await client.catalog("linear");
    expect(page.entries[0].options[0].kind).toBe("sign_in");
    const res = await client.connectApp({ catalog: "app.linear/linear", option: "remote-0", values: {} });
    expect(res.sign_in_url).toContain("linear.app");
    expect(JSON.parse(sent.connect).option).toBe("remote-0");
    const after = await client.updatePermissions({ set: { rule: "github.issue_write", level: "ask" } });
    expect(after.ask).toEqual(["github.issue_write"]);
    expect(JSON.parse(sent.permissions).set.level).toBe("ask");
  });

  it("lists, reads, adds and removes skills (ADR 0023)", async () => {
    const posted: string[] = [];
    let removed = "";
    const info = { name: "month-close", description: "Close the books each month.", source: "ghost", path: "/home/op/.config/ghost/skills/month-close", requires: ["mcp:quickbooks"], missing: ["mcp:quickbooks"], files: ["checklist.md"] };
    const client = new GhostClient(
      fakeTransport({
        "GET /skills": () => [info],
        "GET /skills/month-close": () => ({ name: "month-close", body: "# Month close\n\nReconcile first.", files: ["checklist.md"] }),
        "POST /skills": (body) => {
          posted.push(body);
          return info;
        },
        "DELETE /skills/month-close": () => {
          removed = "month-close";
          return { ok: true, detail: null };
        },
      }),
    );
    const skills = await client.skills();
    expect(skills[0].missing).toEqual(["mcp:quickbooks"]);
    expect((await client.skill("month-close")).body).toContain("Reconcile");
    await client.addSkill({ path: "/home/op/Downloads/month-close" });
    await client.addSkill({ path: "/home/op/Downloads/month-close", replace: true });
    expect(posted.map((b) => JSON.parse(b))).toEqual([
      { path: "/home/op/Downloads/month-close", name: null, replace: false },
      { path: "/home/op/Downloads/month-close", name: null, replace: true },
    ]);
    expect((await client.removeSkill("month-close")).ok).toBe(true);
    expect(removed).toBe("month-close");
  });

  it("retires and rehires an agent, and reads Ghost's folder (ADR 0035)", async () => {
    const posts: Record<string, string> = {};
    const watch = { name: "ci", app: "github", read: "list_workflow_runs", every_secs: 60, steps: ["check"], response: "tell", urgency: "notify", last_run: null, last_ok: null, error: null, seen: 0, open: 0 };
    const hook = { name: "ci", path: "/hooks/ci", verify: "github", events: ["workflow_run"], on: true, off_reason: null, accepted: {}, rejected: {}, last: null };
    const client = new GhostClient(
      fakeTransport({
        "POST /conversations/brand/retire": () => ({ ok: true, detail: null }),
        "POST /conversations/brand/rehire": () => ({ ok: true, detail: "not retired" }),
        "GET /conversations": () => [],
        "GET /rules": () => ({ path: "~/.config/ghost/AGENTS.md", text: "# Ghost\n" }),
        "POST /rules": (body) => {
          posts.rule = body;
          return { proposal_id: "p1", target: "Ghost's rules", status: "success", applied: ["add the rule: UK dates."], failed_step: null, error: null, state_now: "3 line(s) of rules", summary: "Applied." };
        },
        "GET /outputs": () => [{ name: "week.html", path: "~/.config/ghost/out/week.html", bytes: 13, modified: "x" }],
        "GET /watches": () => ({ watches: [watch], hooks: [hook], listening: ["127.0.0.1:8766"], problems: [] }),
      }),
    );
    expect((await client.retireConversation("brand")).ok).toBe(true);
    expect((await client.rehireConversation("brand")).detail).toBe("not retired");
    expect(await client.conversations(false)).toEqual([]);
    expect((await client.rules()).text).toBe("# Ghost\n");
    expect((await client.addRule("UK dates.")).status).toBe("success");
    expect(JSON.parse(posts.rule)).toEqual({ text: "UK dates." });
    expect((await client.outputs())[0].name).toBe("week.html");
    const watching = await client.watches();
    expect(watching.watches[0].app).toBe("github");
    expect(watching.hooks?.[0].path).toBe("/hooks/ci");
    expect(watching.listening).toEqual(["127.0.0.1:8766"]);
  });

  it("lists, adds, pauses, runs and removes a schedule (ADR 0047)", async () => {
    const sent: Record<string, string> = {};
    const schedule = {
      id: "s1", name: "morning check", agent: "ledger", instruction: "Check the build.", kind: "cron", at: null, every: null, cron: "0 9 * * 1-5",
      time_zone: "America/Detroit", summary: "0 9 * * 1-5 (America/Detroit)", enabled: true, created_by: "operator", created_at: "x", updated_at: "x",
      next_run: "x", last_run: null, last_outcome: null, last_error: null, running: false, active_hours: null, grace_minutes: 120,
      max_runtime_minutes: 10, max_turns: 30, delete_after_run: false, skills: [], urgency: "notify", notify_failure: true, check: null,
    };
    const run = { id: "r1", schedule: "s1", source: "run_now", agent: "ledger", name: "morning check", status: "ok", scheduled_for: "x", started_at: "x", finished_at: "x", answer: "Green.", error: null, delivery: "delivered", retries: 0, model_calls: 1, tool_calls: 0 };
    const client = new GhostClient(
      fakeTransport({
        "GET /schedules": () => ({ schedules: [schedule], time_zone: "America/Detroit", problems: [] }),
        "POST /schedules": (body) => {
          sent.add = body;
          return schedule;
        },
        "PATCH /schedules/s1": (body) => {
          sent.edit = body;
          return { ...schedule, name: "build check" };
        },
        "POST /schedules/s1/pause": () => ({ ...schedule, enabled: false, next_run: null }),
        "POST /schedules/s1/resume": () => schedule,
        "POST /schedules/s1/run": () => ({ ...run, status: "queued", answer: null }),
        "GET /schedules/s1/runs": () => ({ runs: [run] }),
        "POST /runs/r1/cancel": () => ({ ok: true, detail: null }),
        "DELETE /schedules/s1": () => ({ ok: true, detail: null }),
      }),
    );
    const listed = await client.schedules();
    expect(listed.schedules[0].summary).toBe("0 9 * * 1-5 (America/Detroit)");
    expect((await client.addSchedule({ instruction: "Check the build.", cron: "0 9 * * 1-5", agent: "ledger" })).id).toBe("s1");
    expect(JSON.parse(sent.add)).toEqual({ instruction: "Check the build.", cron: "0 9 * * 1-5", agent: "ledger" });
    expect((await client.editSchedule("s1", { name: "build check" })).name).toBe("build check");
    expect(JSON.parse(sent.edit)).toEqual({ name: "build check" });
    expect((await client.pauseSchedule("s1")).enabled).toBe(false);
    expect((await client.resumeSchedule("s1")).enabled).toBe(true);
    expect((await client.runSchedule("s1")).status).toBe("queued");
    expect((await client.scheduleRuns("s1", 5)).runs[0].answer).toBe("Green.");
    expect((await client.cancelRun("r1")).ok).toBe(true);
    expect((await client.removeSchedule("s1")).ok).toBe(true);
  });

  it("posts a typed turn and surfaces errors", async () => {
    let sent = "";
    const client = new GhostClient(
      fakeTransport({
        "POST /session/say": (body) => {
          sent = body;
          return { ok: true, detail: null };
        },
      }),
    );
    expect((await client.say("hello")).ok).toBe(true);
    expect(JSON.parse(sent)).toEqual({ text: "hello" });
    await expect(client.confirm()).rejects.toBeInstanceOf(ApiError);
  });

  it("gets, lists choices for, links and unlinks a T3 Code thread (ADR 0081, M5)", async () => {
    const sent: Record<string, string> = {};
    const target = {
      environment_id: "local",
      project_id: "proj-ghost",
      thread_id: "thr-voice",
      linked_at: "2026-12-14T20:00:00Z",
    };
    const linkedView = {
      state: "ready" as const,
      verified: true,
      link: target,
      title: "Voice Refactor",
      problem: null,
    };
    const choicesView = {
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
      ],
    };
    const client = new GhostClient(
      fakeTransport({
        "GET /thread-link": () => ({ state: "unlinked", verified: false, link: null, title: null, problem: null }),
        "POST /thread-link/choices": (body) => {
          sent.choices = body;
          return choicesView;
        },
        "PUT /thread-link": (body) => {
          sent.select = body;
          return linkedView;
        },
        "DELETE /thread-link": () => ({ removed: true }),
      }),
    );

    const initial = await client.threadLink();
    expect(initial.state).toBe("unlinked");
    expect(initial.link).toBeNull();

    const byPath = await client.threadLinkChoices({ project_path: "/home/operator/projects/ghost" });
    expect(JSON.parse(sent.choices)).toEqual({ project_path: "/home/operator/projects/ghost" });
    expect(byPath.choices[0].title).toBe("Voice Refactor");

    const byId = await client.threadLinkChoices({ project_id: "proj-ghost" });
    expect(JSON.parse(sent.choices)).toEqual({ project_id: "proj-ghost" });
    expect(byId.project_id).toBe("proj-ghost");

    const saved = await client.setThreadLink({ environment_id: "local", project_id: "proj-ghost", thread_id: "thr-voice" });
    expect(JSON.parse(sent.select)).toEqual({ environment_id: "local", project_id: "proj-ghost", thread_id: "thr-voice" });
    expect(saved.state).toBe("ready");
    expect(saved.verified).toBe(true);
    expect(saved.title).toBe("Voice Refactor");

    const cleared = await client.clearThreadLink();
    expect(cleared).toEqual({ removed: true });
  });

  it("surfaces thread-link HTTP refusals as ApiError with status and detail", async () => {
    const fetchImpl: typeof fetch = async (input, init) => {
      const req = input instanceof Request ? input : new Request(String(input), init);
      const url = new URL(req.url);
      if (req.method === "PUT" && url.pathname === "/thread-link") {
        return new Response(JSON.stringify({ detail: "That thread is read-only and cannot be linked." }), {
          status: 409,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response(JSON.stringify({ detail: "T3 Code is not running." }), {
        status: 503,
        headers: { "content-type": "application/json" },
      });
    };
    const client = new GhostClient({ baseUrl: "http://ghost", fetch: fetchImpl, events: { subscribe: () => () => {} } });

    await expect(client.setThreadLink({ project_id: "proj-1", thread_id: "thr-ro" })).rejects.toMatchObject({
      status: 409,
      detail: "That thread is read-only and cannot be linked.",
    });
    await expect(client.threadLinkChoices({ project_path: "/home/op/repo" })).rejects.toMatchObject({
      status: 503,
      detail: "T3 Code is not running.",
    });
  });

  it("distinguishes the initial snapshot from events", () => {
    expect(isEvent({ type: "log", level: "INFO", message: "m", at: "x" })).toBe(true);
    expect(isEvent({ phase: "passive" } as never)).toBe(false);
    const t = httpTransport("http://x/api");
    expect(t.baseUrl).toBe("http://x/api");
  });
});
