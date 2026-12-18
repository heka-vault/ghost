# Error Reports

When something in an installed release of Ghost breaks, Ghost can send a scrubbed **error
report** so the bug can be fixed: what failed, where in Ghost's code, the version, and coarse
system facts. It **never** sends dictated words, audio, clipboard contents, or secrets.

## When a report is sent

Only from a **released build** (the `.deb` or AppImage from GitHub Releases), and only while
**Send scrubbed error reports** is enabled (**Settings › Privacy & App**; on by default and
explained during setup). A development build from a git checkout never sends reports.

Reports are sent for:

- Rust panics in `ghostd` or `heka-ghost-desktop`;
- Unhandled UI errors in the companion window or floating dictation bubble;
- Specific runtime failures (speech model load/download errors, audio capture/output failures,
  updater errors, or daemon supervisor crashes).

Rate limits: the same failure fingerprint is sent at most once per hour, and at most 30 reports
per day.

## What a report carries

| Field | Description |
|---|---|
| `event` | Always `$exception`. |
| `distinct_id` | Random install ID created for error reports; deleted when you turn reports off. |
| `timestamp` | UTC timestamp of the failure. |
| `$exception_list` | Error type, scrubbed message (empty when not Ghost's own code), and code stack frames (`file:line` in Ghost's source; JS frames carry `chunk_id` resolved server-side via source maps uploaded at release time — source maps never ship inside the app). |
| `$exception_fingerprint` | Hash grouping identical failures. |
| `$process_person_profile`, `$geoip_disable` | `false` and `true`: no user profile and no IP geolocation lookup. |
| `ghost_kind` | `panic`, `page`, `failure`, or `test`. |
| `ghost_version`, `$lib_version` | Ghost version string (`YYYY.M.N`). |
| `ghost_component` | `daemon`, `shell`, `floating`, or `page`. |
| `ghost_facts` | Closed set of coarse facts (e.g., panic location, component, HTTP status class `5xx`, speech component such as `parakeet`, `silero`, or `onnxruntime`). Values looking like paths are replaced with `other`. |
| `os_name`, `os_version` | From `/etc/os-release` (e.g., `Ubuntu`, `24.04`). |
| `session_type` | `wayland`, `x11`, `tty`, or `unknown`. |
| `arch` | `x86_64`, `aarch64`. |
| `installed_as` | `deb`, `appimage`, or `checkout`. |

## What a report never carries

Dictated words or History entries; audio; Tidy provider responses or prompts; secrets or vault
contents (redacted first by `ghost_core::redact`); your username, hostname, email, or home
paths (replaced with `~`); URL queries; IP addresses; or contents of `~/.config/ghost` /
`~/.local/share/ghost`.

## Example payload

```json
{
  "api_key": "(Ghost's project key)",
  "event": "$exception",
  "distinct_id": "5b0f3c1e-8d2a-4e57-9a61-2c7d40e8b913",
  "timestamp": "2026-12-18T13:34:48.434Z",
  "properties": {
    "$exception_list": [
      {
        "type": "panic",
        "value": "index out of bounds",
        "mechanism": { "handled": false, "synthetic": false, "type": "generic" },
        "stacktrace": {
          "type": "raw",
          "frames": [
            {
              "platform": "custom",
              "lang": "rust",
              "function": "ghostd::dictation::Dictation::finish",
              "filename": "crates/ghostd/src/dictation/mod.rs",
              "lineno": 288,
              "colno": 14,
              "in_app": true,
              "resolved": true
            },
            {
              "platform": "custom",
              "lang": "rust",
              "function": "ghost_infer::parakeet::Parakeet::transcribe",
              "filename": "crates/ghost-infer/src/parakeet.rs",
              "lineno": 196,
              "colno": 27,
              "in_app": true,
              "resolved": true
            }
          ]
        }
      }
    ],
    "$exception_fingerprint": "9c41d07a2be35f18",
    "$process_person_profile": false,
    "$geoip_disable": true,
    "$lib": "ghost-reports",
    "$lib_version": "2026.12.7",
    "ghost_kind": "panic",
    "ghost_version": "2026.12.7",
    "ghost_component": "daemon",
    "ghost_facts": { "location": "crates/ghost-infer/src/parakeet.rs:196:27", "thread": "tokio-runtime-worker" },
    "os_name": "Ubuntu",
    "os_version": "24.04",
    "session_type": "wayland",
    "arch": "x86_64",
    "installed_as": "deb"
  }
}
```

## Turning it off & inspecting sent reports

- **Desktop UI**: **Settings › Privacy & App › Send scrubbed error reports** toggles reporting
  and shows the last 20 reports sent from this machine.
- **CLI**: `ghostd reports status`, `ghostd reports off`, `ghostd reports on`, and
  `ghostd reports test` (sends a single report marked `test` and prints the exact JSON).

Turning reports off stops sending immediately, clears pending reports, and deletes the random
`install-id`.

## Storage location

`~/.local/share/ghost/reports/` (`0600` files): `install-id`, `spool/` (capped at 50 items /
512 KB), `sent/` (last 20 sent), `ledger.json` (rate-limit ledger), and `off` (sentinel file
when disabled). Deleting the directory with Ghost stopped removes all state cleanly.
