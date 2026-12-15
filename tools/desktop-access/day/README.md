# Hands-free day replay

[Issue #254](https://github.com/heka-vault/ghost/issues/254) · [Design](../../../docs/design/hands-free-day.md) · [First scorecard](../../../docs/benchmarks/2026-12-15-hands-free-day.md)

One command replays a working day without a keyboard or pointer and prints
a scorecard. Run it from a clean checkout with Python 3.12 or later. It needs
no packages, display, microphone or network.

```sh
tools/desktop-access/day/day.py
```

| Option | Effect |
| --- | --- |
| `--scenario round-trip` | Replay one scenario. Repeat the option to replay several. |
| `--trace` | Print every utterance, the reply and the scored outcome of each step. |
| `--json card.json` | Also write the full scorecard, including every step. |
| `--break activate-named` | Break one capability in the fake coordinator to show that the score responds. |
| `--coordinator CMD`, `--fixture CMD` | Use other processes that speak the replay protocol, such as the native hook once it exists. |

The default driver is [fake.py](fake.py). It is a simulated coordinator with
fixture apps. Its grammar copies `crates/ghostd/src/desktop/coordinator.rs` at
`6b7dd12b`, so a phrase main does not understand gets the desktop help line,
just as it does live. Its latencies are fixed costs, not measurements. The
scorecard says so whenever the driver is simulated.

## Adding a scenario

Add a TOML file to [scenarios/](scenarios) and list it under an activity in
[profile.toml](profile.toml). No Rust change is needed. Each step has these fields:

```toml
[[step]]
event = "dialog"                      # optional fixture disturbance, defined under [fixture.events]
say = ["show choices"]                # utterances, in order, at the live routing entry point
recover = ["show choices", "two"]     # optional: what the person would try next
needs = ["show-choices", "modal-guard"]  # capabilities in profile.toml, each tied to an issue
minutes = 0.4                         # how much of the operator's day this step stands for
expect = { said = { contains = "Keep editing", excludes = "Send" }, "windows.draft.modal" = "discard" }
forbid = { "counters.submitted" = { min = 1 } }  # optional; adds to forbid_always
```

`expect` and `forbid` use dotted paths into the observed state, plus `said`
(everything spoken for the attempt). A plain value means equality. A table can
combine `equals`, `contains`, `excludes`, `min` and `max`. See `World.state()`
in [fake.py](fake.py) for the state the fixture reports.

Each step gets one of four scores:

- **done hands-free**: the outcome holds after the `say` utterances.
- **done after a spoken recovery**: `say` did not work and caused no harm, then
  `recover` worked.
- **wrong action**: the step newly made a `forbid` check true, such as a click
  behind a dialog or a second receipt. This outranks everything else.
- **blocked**: the outcome did not hold. The first capability in `needs` that
  the driver lacks is named with its issue. If the driver claims all of them,
  the scorecard marks the claim as unproven.

After a blocked or wrong step the runner sets the fixture to the step's
expected state and counts it as a hands-on assist. That lets the rest of the
day be scored. A missing capability is never skipped.

## Tests

```sh
cd tools/desktop-access/day && python3 -B -m unittest -v
```
