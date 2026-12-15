/**
 * Targeted mock handler for Ghost's linked T3 Code thread routes (ADR 0081, M5).
 * Synthetic in-memory fixtures only: never invokes `t3`, reads disk, or sends commands.
 */
import type {
  ThreadChoiceView,
  ThreadLinkChoicesView,
  ThreadLinkTarget,
  ThreadLinkUnlinkView,
  ThreadLinkView,
} from "@ghost/client-ts";

import { HttpError } from "./errors";

const ENV_ID = "local";
const PROJECT_ID = "proj-ghost";
const PROJECT_PATH = "/home/operator/projects/ghost";

interface FakeThread {
  environment_id: string;
  project_id: string;
  thread_id: string;
  title: string;
  status: string;
  read_only: boolean;
  updated_at: string;
}

const FAKE_THREADS: FakeThread[] = [
  {
    environment_id: ENV_ID,
    project_id: PROJECT_ID,
    thread_id: "thr-voice-refactor",
    title: "Voice refactor",
    status: "idle",
    read_only: false,
    updated_at: "2026-12-14T19:45:00Z",
  },
  {
    environment_id: ENV_ID,
    project_id: PROJECT_ID,
    thread_id: "thr-docs-cleanup",
    title: "Docs cleanup",
    status: "waiting",
    read_only: false,
    updated_at: "2026-12-14T18:10:00Z",
  },
  {
    environment_id: ENV_ID,
    project_id: PROJECT_ID,
    thread_id: "thr-release-archive",
    title: "Release archive",
    status: "completed",
    read_only: true,
    updated_at: "2026-12-10T12:00:00Z",
  },
];

function validIdentifier(value: unknown): value is string {
  return (
    typeof value === "string" &&
    value.length > 0 &&
    value.length <= 256 &&
    !value.startsWith("-") &&
    // eslint-disable-next-line no-control-regex
    !/[\u0000-\u001F\u007F\s/\\]/.test(value)
  );
}

function validAbsolutePath(value: unknown): value is string {
  return (
    typeof value === "string" &&
    value.trim().length > 0 &&
    value.length <= 4096 &&
    value.startsWith("/") &&
    // eslint-disable-next-line no-control-regex
    !/[\u0000-\u001F\u007F]/.test(value)
  );
}

export class MockThreadLink {
  private link: ThreadLinkTarget | null = null;

  view(): ThreadLinkView {
    if (!this.link) {
      return { state: "unlinked", verified: false, link: null, title: null, problem: null };
    }
    const found = FAKE_THREADS.find(
      (t) =>
        t.environment_id === this.link!.environment_id &&
        t.project_id === this.link!.project_id &&
        t.thread_id === this.link!.thread_id,
    );
    if (!found) {
      return {
        state: "broken",
        verified: false,
        link: this.link,
        title: null,
        problem: "The linked thread was not found in T3 Code.",
      };
    }
    if (found.read_only) {
      return {
        state: "read_only",
        verified: true,
        link: this.link,
        title: found.title,
        problem: "The linked thread is read-only and cannot accept commands.",
      };
    }
    return {
      state: "ready",
      verified: true,
      link: this.link,
      title: found.title,
      problem: null,
    };
  }

  handle(method: string, path: string, b: Record<string, unknown>): unknown {
    if (method === "GET" && path === "/thread-link") {
      return this.view();
    }
    if (method === "POST" && path === "/thread-link/choices") {
      const hasId = b.project_id != null;
      const hasPath = b.project_path != null;
      if (hasId === hasPath) {
        throw new HttpError(422, hasId ? "Provide only one of project_id or project_path." : "Provide either project_id or project_path.");
      }
      if (hasId) {
        if (!validIdentifier(b.project_id)) throw new HttpError(422, "Invalid project_id.");
        if (b.project_id !== PROJECT_ID) throw new HttpError(404, "T3 project not found.");
      } else {
        if (!validAbsolutePath(b.project_path)) throw new HttpError(422, "project_path must be an absolute path.");
        if (b.project_path.replace(/\/+$/, "") !== PROJECT_PATH) throw new HttpError(404, "T3 project not found.");
      }
      const choices: ThreadChoiceView[] = FAKE_THREADS.map((t) => ({
        ...t,
        linked:
          !!this.link &&
          this.link.environment_id === t.environment_id &&
          this.link.project_id === t.project_id &&
          this.link.thread_id === t.thread_id,
      }));
      const res: ThreadLinkChoicesView = {
        environment_id: ENV_ID,
        project_id: PROJECT_ID,
        choices,
      };
      return res;
    }
    if (method === "PUT" && path === "/thread-link") {
      const envId = b.environment_id == null ? ENV_ID : b.environment_id;
      if (!validIdentifier(envId) || !validIdentifier(b.project_id) || !validIdentifier(b.thread_id)) {
        throw new HttpError(422, "Provide valid project_id and thread_id.");
      }
      if (envId !== ENV_ID) {
        throw new HttpError(422, "That T3 environment is not supported by this daemon.");
      }
      const found = FAKE_THREADS.find((t) => t.thread_id === b.thread_id);
      if (!found) throw new HttpError(404, "That T3 thread was not found.");
      if (found.project_id !== b.project_id) throw new HttpError(409, "That thread belongs to a different T3 project.");
      if (found.read_only) throw new HttpError(409, "That thread is read-only and cannot be linked.");
      this.link = {
        environment_id: envId,
        project_id: b.project_id,
        thread_id: b.thread_id,
        linked_at: new Date().toISOString(),
      };
      return this.view();
    }
    if (method === "DELETE" && path === "/thread-link") {
      const removed = this.link !== null;
      this.link = null;
      const res: ThreadLinkUnlinkView = { removed };
      return res;
    }
    return undefined;
  }
}
