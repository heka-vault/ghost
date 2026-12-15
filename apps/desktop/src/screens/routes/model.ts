/**
 * Owner: routes. Notification route choices and pure update logic for the Notification routes
 * screen (#/settings/developer/notifications). Kept free of React so tests run it in Node.
 */
import type { RoutesView } from "@ghost/client-ts";

export type RouteName = RoutesView["enabled"][number];

/** Quietest first, as the engine climbs them. */
export const ROUTE_CHOICES: { name: RouteName; title: string; help: string; later?: string }[] = [
  { name: "digest", title: "When you next wake Ghost", help: "Ghost opens with what is waiting. Always on." },
  { name: "desk", title: "Ghost asks at the desk", help: "A chime and your greeting, then it waits for your reply before it says anything else. Silence moves on." },
  { name: "desktop", title: "Desktop notification", help: "On this computer. “Got it” in the notification counts as heard." },
  { name: "sms", title: "Text message", help: "Through a carrier app you connect, such as Bird. Carries a count, not titles, unless you say so.", later: "Needs a carrier app" },
  { name: "whatsapp", title: "WhatsApp", help: "Through a carrier app you connect, such as Bird.", later: "Needs a carrier app" },
];

const SHOWN = new Set<string>(ROUTE_CHOICES.map((r) => r.name));

/**
 * Toggle one visible route while keeping canonical ladder order for visible choices and
 * preserving any other or unknown route values already in the user's policy file.
 */
export function toggleRoute(enabled: readonly RouteName[], name: RouteName, on: boolean): RouteName[] {
  const known = ROUTE_CHOICES.map((r) => r.name).filter((n) => (n === name ? on : n === "digest" || enabled.includes(n)));
  const preserved = enabled.filter((n) => !SHOWN.has(n));
  return Array.from(new Set([...known, ...preserved])) as RouteName[];
}
