import "@fontsource-variable/inter/opsz.css";
import "@fontsource-variable/jetbrains-mono";
import "./ui/tokens.css";
import "./ui/base.css";
import "./ui/components.css";

import { GhostClient } from "@ghost/client-ts";
import { GhostProvider } from "@ghost/ui";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App } from "./app/App";
import { installErrorReporting } from "./app/reportError";
import { makeTransport } from "./transport";

async function boot() {
  installErrorReporting("main");
  const transport = await makeTransport();
  const client = new GhostClient(transport);
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <GhostProvider client={client}>
        <App />
      </GhostProvider>
    </StrictMode>,
  );
}

void boot();
