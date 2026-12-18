import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

/**
 * Unit and component tests for the desktop app.
 * Plain Node tests live under `test/*.test.ts`; React component tests live under `src/*.test.tsx`
 * and run in `happy-dom`. Kept separate from `vite.config.ts` so `define` (`__GHOST_WINDOW_BUILD__`)
 * stays controlled by tests.
 */
export default defineConfig({
  plugins: [react()],
  test: {
    include: ["test/**/*.test.ts", "src/**/*.test.{ts,tsx}"],
    environment: "node",
  },
});
