/**
 * /llms.txt: what Ghost Desktop is in a few lines, for a model that lands on the site, with its
 * state stated plainly and links to the docs. /agents.md (docs/agent-setup.md) is still served:
 * it sets up the Ghost app and daemon that Ghost Desktop runs.
 */
const REPO = "https://github.com/heka-vault/ghost";

const text = `# Ghost Desktop

> Ghost Desktop is a voice-controlled desktop for Linux (Ubuntu 26.04, amd64), in development and not released. It is a login session built on a patched Sway compositor with Ghost's own hooks: Ghost sees every frame and acts with real pointer and keyboard input. Speech is recognised on the machine; decisions are short typed questions to the Jev decision engine (TypeSafe's API), not a large language model. Open source, MIT.

## State

- Works in test sessions: the compositor and its hooks, input, the decision layer, the screen map, dictation and voice routing.
- In progress: one spoken request travelling the whole loop on Ghost Desktop, and the installable package.
- Every measurement is in ${REPO}/tree/main/docs/benchmarks with how it was measured.

## Docs

- [README](${REPO}#readme): status, layers, building and trying it
- [Run the Ghost desktop on Ubuntu 26.04](${REPO}/blob/main/docs/ghost-desktop-session.md)
- [North star](${REPO}/blob/main/docs/design/ghost-north-star.md): what is decided and the milestones
- [Setup guide for the Ghost app and daemon, for coding agents](https://heyghost.app/agents.md)
`;

export function GET() {
  return new Response(text, { headers: { "content-type": "text/plain; charset=utf-8" } });
}
