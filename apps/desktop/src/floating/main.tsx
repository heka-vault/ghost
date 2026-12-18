/**
 * The floating dictation bubble (`floating.html`), loaded by `heka-ghost-desktop --floating`.
 * Click-through overlay positioned beside the active cursor or pointer while dictating.
 */
import "@fontsource-variable/inter/opsz.css";
import "@fontsource-variable/jetbrains-mono";
import "./floating.css";

import { GhostClient } from "@ghost/client-ts";
import { GhostProvider } from "@ghost/ui";
import { createRoot } from "react-dom/client";

import { installErrorReporting } from "../app/reportError";
import { makeTransport } from "../transport";
import { FloatingRoom } from "./Floating";

async function boot() {
  installErrorReporting("floating");
  const transport = await makeTransport();
  createRoot(document.getElementById("root")!).render(
    <GhostProvider client={new GhostClient(transport)}>
      <FloatingRoom />
    </GhostProvider>,
  );
}

void boot();
