/**
 * /llms.txt: what Ghost is in a few lines, for a model that lands on the site, with links to
 * the live docs. /agents.md (docs/agent-setup.md) sets up the Ghost app and daemon.
 */
const REPO = "https://github.com/heka-vault/ghost";

const text = `# Ghost

> Ghost is a fast, 100% local dictation companion for Linux. Hold or tap one key in any application, speak naturally, and Ghost transcribes locally on your machine using Silero VAD and Parakeet TDT 0.6B v3 via ONNX Runtime, inserting text directly at your cursor. Zero telemetry, zero error reporting, open source, MIT.

## Docs

- [README](${REPO}#readme): overview, architecture, building and trying it
- [Dictation guide](${REPO}/blob/main/docs/dictation.md): hotkeys, delivery, Tidy, snippets, History, and privacy
- [Architecture](${REPO}/blob/main/docs/architecture.md): crate layout, daemon lifecycle, and desktop shell
- [Setup guide for coding agents](https://heyghost.app/agents.md)
`;

export function GET() {
  return new Response(text, { headers: { "content-type": "text/plain; charset=utf-8" } });
}
