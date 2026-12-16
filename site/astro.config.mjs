// heyghost.app: static, no server, no script, no analytics, nothing fetched from anyone else.
// One page about Ghost Desktop (src/pages/index.astro), its plain-text companions (/llms.txt,
// /agents.md) and the files in public/, which are copied as they are. public/oauth/client.json is
// Ghost's OAuth client metadata document, published at https://heyghost.app/oauth/client.json:
// connected apps depend on that address, so it never moves (site:verify checks it).
import sitemap from "@astrojs/sitemap";
import { defineConfig } from "astro/config";

export default defineConfig({
  site: "https://heyghost.app",
  trailingSlash: "ignore",
  output: "static",
  integrations: [sitemap()],
  // Nothing on the site calls home; Astro's own telemetry is a build-time setting (ASTRO_TELEMETRY_DISABLED in CI).
  devToolbar: { enabled: false },
  build: { inlineStylesheets: "auto", format: "directory" },
});
