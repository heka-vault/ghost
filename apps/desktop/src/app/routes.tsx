/**
 * The route registry. One entry per route; the shell builds navigation, document titles,
 * error boundaries and connection gating from it. Every screen is React.lazy, so a screen
 * that throws while loading or rendering takes down only itself.
 *
 * Owned by the foundation. To add a route, follow docs/design-system.md#adding-a-route.
 */
import {
  Activity,
  BellRing,
  Blocks,
  BookOpen,
  Cpu,
  Ghost,
  Inbox,
  Info,
  KeyRound,
  LayoutGrid,
  type LucideIcon,
  PanelTop,
  PlugZap,
  Repeat,
  ScrollText,
  Settings,
  Settings2,
  Sun,
  Trash2,
  Volume2,
  Wrench,
} from "lucide-react";
import { type ComponentType, lazy, type LazyExoticComponent } from "react";

import { matchPath } from "./router";

export interface RouteProps {
  /** Path parameters, e.g. { name: "mail" } for #/apps/mail. */
  params: Record<string, string>;
}

export type RouteKind = "screen" | "prototype" | "foundation";

export interface RouteDef {
  id: string;
  /** Patterns tried in order; `:name` is a segment, `:name?` optional. */
  patterns: string[];
  /** Path used for links to this route. */
  path: string;
  owner: string;
  /** Document title and default nav label. */
  title: string;
  kind: RouteKind;
  /** `app`: inside the sidebar shell. `bare`: rendered alone (tray popover). */
  chrome: "app" | "bare";
  /** Show the "Ghost isn't running" state instead of the screen when the daemon is down. */
  needsDaemon: boolean;
  /** `footer`: the pinned Settings row. */
  nav?: { label: string; icon: LucideIcon; group: "main" | "footer" | "prototype" };
  /** A page of Settings: the shell puts the settings nav beside it (SETTINGS_PAGES). */
  area?: "settings";
  /** Narrows a pattern's match, for a `:param` that takes only some values. */
  accept?: (params: Record<string, string>) => boolean;
  /** Null when the route is not part of this build (prototypes in production). */
  component: LazyExoticComponent<ComponentType<RouteProps>> | null;
}

const DEV = import.meta.env.DEV;

export const ROUTES: RouteDef[] = [
  {
    // The conversation screen: Ghost's own page, where every wake lands, and the desk's home (ADR
    // 0079: the interface is the conversation). The rail's presence is the way here.
    id: "session",
    patterns: ["/"],
    path: "/",
    owner: "session",
    title: "Conversation",
    kind: "screen",
    chrome: "app",
    needsDaemon: true,
    component: lazy(() => import("../screens/session")),
  },
  {
    id: "apps",
    // Its own place, not a page of Settings: too important to hide there (the owner, 2026-11-12).
    patterns: ["/apps/:name?"],
    path: "/apps",
    owner: "apps",
    title: "Apps",
    kind: "screen",
    chrome: "app",
    needsDaemon: true,
    nav: { label: "Apps", icon: Blocks, group: "main" },
    component: lazy(() => import("../screens/apps")),
  },
  {
    id: "skills",
    patterns: ["/settings/developer/skills"],
    path: "/settings/developer/skills",
    owner: "skills",
    title: "Skills",
    kind: "screen",
    chrome: "app",
    needsDaemon: true,
    area: "settings",
    component: lazy(() => import("../screens/skills")),
  },
  {
    id: "routes",
    patterns: ["/settings/developer/notifications"],
    path: "/settings/developer/notifications",
    owner: "routes",
    title: "Notification routes",
    kind: "screen",
    chrome: "app",
    needsDaemon: true,
    area: "settings",
    component: lazy(() => import("../screens/routes")),
  },
  {
    id: "audit",
    patterns: ["/settings/developer/audit"],
    path: "/settings/developer/audit",
    owner: "audit",
    title: "Audit log",
    kind: "screen",
    chrome: "app",
    needsDaemon: true,
    area: "settings",
    component: lazy(() => import("../screens/audit")),
  },
  {
    // The Hearing test (ADR 0042): record takes, check each, score how well Ghost hears. A full
    // screen of its own, off the rail since 2026-11-14: Settings › Sound (“Test what Ghost hears”),
    // the microphone's note there, Wake takes and the first run lead here.
    id: "hear",
    patterns: ["/hear/:tab?/:id?"],
    path: "/hear",
    owner: "hear",
    title: "Hearing test",
    kind: "screen",
    chrome: "app",
    needsDaemon: true,
    accept: (p) => !p.tab || (["sessions", "runs", "plan", "wake"].includes(p.tab) && (!p.id || p.tab === "runs")),
    component: lazy(() => import("../screens/hear")),
  },
  {
    // General, Model, Sound, About, Developer, and under them Passwords and Outside tools: one
    // screen, so moving between them keeps one draft (a typed password included) and one save bar.
    id: "settings",
    // `/settings/sound/audio` lands on a section, as `?section=audio` does: a waiting note's place.
    patterns: ["/settings/:page/:section?"],
    path: "/settings/general",
    owner: "settings",
    title: "Settings",
    kind: "screen",
    chrome: "app",
    needsDaemon: true,
    nav: { label: "Settings", icon: Settings2, group: "footer" },
    area: "settings",
    accept: (p) => SETTINGS_SCREEN_PAGES.includes(p.page) && (!p.section || /^[a-z-]+$/.test(p.section)),
    component: lazy(() => import("../screens/settings")),
  },
  {
    // The first run (2026-11-12): from nothing to a first spoken answer. Not on the rail; the
    // shell's "Finish setup" and Settings › General lead here.
    id: "welcome",
    patterns: ["/welcome"],
    path: "/welcome",
    owner: "onboarding",
    title: "Set up Ghost",
    kind: "screen",
    chrome: "app",
    needsDaemon: false,
    component: lazy(() => import("../screens/onboarding")),
  },
  // ------------------------------------------------------------- prototypes (dev + mock only)
  {
    id: "review",
    patterns: ["/review"],
    path: "/review",
    owner: "review",
    title: "Review queue",
    kind: "prototype",
    chrome: "app",
    needsDaemon: false,
    nav: { label: "Review queue", icon: Inbox, group: "prototype" },
    component: DEV ? lazy(() => import("../prototypes/review")) : null,
  },
  {
    id: "tray",
    patterns: ["/tray"],
    path: "/tray",
    owner: "tray",
    title: "Tray",
    kind: "prototype",
    chrome: "bare",
    needsDaemon: false,
    nav: { label: "Tray", icon: PanelTop, group: "prototype" },
    component: DEV ? lazy(() => import("../prototypes/tray")) : null,
  },
  {
    id: "mascot",
    patterns: ["/mascot/:view?"],
    path: "/mascot",
    owner: "mascot",
    title: "Mascot",
    kind: "prototype",
    chrome: "app",
    needsDaemon: false,
    nav: { label: "Mascot", icon: Ghost, group: "prototype" },
    component: DEV ? lazy(() => import("../prototypes/mascot")) : null,
  },
  { id: "concepts", patterns: ["/concepts/:name?"], path: "/concepts/instrument", owner: "design", title: "Concepts", kind: "prototype", chrome: "bare", needsDaemon: false, component: DEV ? lazy(() => import("../design/concepts")) : null }, // Two far concepts for review only (docs/design/concepts-2026-11.md).
  {
    id: "gallery",
    patterns: ["/gallery"],
    path: "/gallery",
    owner: "foundation",
    title: "Gallery",
    kind: "foundation",
    chrome: "app",
    needsDaemon: false,
    nav: { label: "Gallery", icon: LayoutGrid, group: "prototype" },
    component: DEV ? lazy(() => import("../screens/gallery")) : null,
  },
];

/**
 * Settings: one place with a page per topic and its own nav (the operator's call,
 * 2026-10-28). Since 2026-11-14 (ADR 0073) five pages a newcomer sees, in this order, and a
 * sixth, Developer, once the version on About has been clicked seven times. Each page is
 * `#/settings/<id>`; `#/settings` is the first.
 *
 * Under a page, a sub-page keeps its parent's place in the nav: Remove Ghost under General, and the
 * advanced pages (Passwords, Skills, Outside tools, the Audit log, notification routes) under
 * Developer, each at `#/settings/developer/<id>`. A sub-page is reachable by its address and
 * from where it is used whether or not Developer is in the nav: Developer is not a lock.
 */
export interface SettingsPage {
  id: string;
  label: string;
  icon: LucideIcon;
  path: string;
  /** A sub-page: the nav marks this page as the current one. */
  parent?: string;
}
const page = (id: string, label: string, icon: LucideIcon): SettingsPage => ({ id, label, icon, path: `/settings/${id}` });
const sub = (parent: string, id: string, label: string, icon: LucideIcon, path?: string): SettingsPage => ({
  id,
  label,
  icon,
  parent,
  path: path ?? (parent === "developer" ? `/settings/developer/${id}` : `/settings/${id}`),
});
/** The pages in the nav for everyone. */
export const SETTINGS_PAGES: SettingsPage[] = [
  page("general", "General", Settings),
  page("model", "Model", Cpu),
  page("sound", "Sound", Volume2),
  page("about", "About", Info),
];
/** The page the version's seven clicks add to the nav (app/developer.ts). */
export const DEVELOPER_PAGE: SettingsPage = page("developer", "Developer", Wrench);
/** The sub-pages: in no nav, each under its parent. */
export const SETTINGS_SUBPAGES: SettingsPage[] = [
  // One row on General opens it (the flow review, 2026-11-14): six kinds, unchanged.
  sub("general", "remove", "Remove Ghost from this computer", Trash2, "/settings/general/remove"),
  sub("developer", "passwords", "Passwords", KeyRound),
  sub("developer", "skills", "Skills", BookOpen),
  sub("developer", "tools", "Outside tools", PlugZap),
  sub("developer", "audit", "Audit log", ScrollText),
  sub("developer", "notifications", "Notification routes", BellRing),
  sub("developer", "live", "Live views", Activity),
];
/** The pages the settings screen itself draws; the rest are their owners' screens. */
export const SETTINGS_SCREEN_PAGES = ["general", "model", "sound", "about", "developer", "remove"];
/** The developer sub-pages the settings screen draws (`/settings/developer/<id>`). */
export const DEVELOPER_SCREEN_PAGES = ["passwords", "tools", "live"];

/**
 * The settings page a path is on, sub-pages included ("sound" for /settings/sound,
 * "passwords" for /settings/developer/passwords), or null.
 */
export function settingsPageOf(path: string): SettingsPage | null {
  const [, area, id, more] = path.split("/");
  if (area !== "settings") return null;
  const deeper = more ? SETTINGS_SUBPAGES.find((p) => p.path === `/settings/${id}/${more}`) : undefined;
  if (deeper) return deeper;
  if (id === "developer" && more) return SETTINGS_SUBPAGES.find((p) => p.parent === "developer" && p.id === more) ?? DEVELOPER_PAGE;
  if (id === "developer") return DEVELOPER_PAGE;
  return SETTINGS_PAGES.find((p) => p.id === id) ?? SETTINGS_SUBPAGES.find((p) => p.parent !== "developer" && p.id === id) ?? null;
}

/** The address of a settings page or sub-page by its id ("passwords" → /settings/developer/passwords). */
export function settingsPath(id: string): string {
  return [...SETTINGS_PAGES, DEVELOPER_PAGE, ...SETTINGS_SUBPAGES].find((p) => p.id === id)?.path ?? `/settings/${id}`;
}

/** The nav item a settings page belongs under: itself, or its parent. */
export function settingsNavId(p: SettingsPage): string {
  return p.parent ?? p.id;
}

/**
 * Old addresses and where they live now, so links in notes, docs and bookmarks keep working.
 * The shell replaces the hash; the query before it (a mock scenario, an audit filter) stays.
 */
export const REDIRECTS: { from: string; to: (p: Record<string, string>) => string }[] = [
  { from: "/settings", to: () => SETTINGS_PAGES[0].path },
  // The simpler Settings (ADR 0073, 2026-11-14): eleven pages became five, and Developer.
  // Old bookmarks land on Ghost without opening a stored transcript.
  { from: "/settings/agents/:slug?", to: () => "/" },
  { from: "/agents/:slug?", to: () => "/" },
  { from: "/agents/:slug/settings", to: () => "/" },
  { from: "/settings/passwords/:section?", to: () => "/settings/developer/passwords" },
  { from: "/settings/skills", to: () => "/settings/developer/skills" },
  { from: "/settings/tools/:section?", to: () => "/settings/developer/tools" },
  { from: "/settings/audit", to: () => "/settings/developer/audit" },
  { from: "/settings/notifications", to: () => "/settings/developer/notifications" },
  // The version, its build and the updates moved from General to About.
  { from: "/settings/general/about", to: () => "/settings/about" },
  { from: "/settings/general/updates", to: () => "/settings/about/updates" },
  // What needs you was Today's first block (2026-11-12); Today and On its own were removed for
  // the conversation (ADR 0079), where what waits for the operator arrives as messages.
  { from: "/waiting", to: () => "/" },
  { from: "/session", to: () => "/" },
  { from: "/on-its-own", to: () => "/" },
  // Apps was a page of Settings until the owner moved it out (2026-11-12).
  { from: "/settings/apps/:name?", to: (p) => (p.name ? `/apps/${encodeURIComponent(p.name)}` : "/apps") },
  // Watching became On its own (2026-11-14), then left for the conversation (ADR 0079);
  // #/departments was its slot before ADR 0035.
  { from: "/watching/:rest?", to: () => "/" },
  { from: "/departments/:slug?/:more?", to: () => "/" },
  // #/servers and #/policy were these screens' addresses before ADR 0034.
  { from: "/servers", to: () => "/apps" },
  { from: "/skills", to: () => "/settings/developer/skills" },
  { from: "/settings/permissions/:section?", to: () => "/settings/general" },
  { from: "/permissions", to: () => "/settings/general" },
  { from: "/policy", to: () => "/settings/general" },
  { from: "/settings/phone/:section?", to: () => "/settings/general" },
  { from: "/phone/:rest?", to: () => "/settings/general" },
  { from: "/routes", to: () => "/settings/developer/notifications" },
  { from: "/audit", to: () => "/settings/developer/audit" },
];

/** Where an old address lives now, or null when the path is current. */
export function redirectFor(path: string): string | null {
  for (const r of REDIRECTS) {
    const params = matchPath(r.from, path);
    if (params) return r.to(params);
  }
  return null;
}

export interface ResolvedRoute {
  route: RouteDef;
  params: Record<string, string>;
}

/**
 * The route for a path, or null for a 404. Routes absent from this build resolve to null. An
 * old address resolves to the route it redirects to, so nothing flashes while the shell
 * replaces the hash.
 */
export function resolve(path: string): ResolvedRoute | null {
  const to = redirectFor(path) ?? path;
  for (const route of ROUTES) {
    if (!route.component) continue;
    for (const p of route.patterns) {
      const params = matchPath(p, to);
      if (params && (!route.accept || route.accept(params))) return { route, params };
    }
  }
  return null;
}

/** The route whose nav item should look selected for a path (prefix match). */
export function navMatch(path: string): string | null {
  const r = resolve(path);
  return r?.route.id ?? null;
}
