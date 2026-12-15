"""Only generated cases go over the wire. Stop on the first error."""

import argparse
import http.client
import json
import os
from time import perf_counter

from jev_trial import GROUPS, HOLD, TUNE, trial

SCREEN = ["speech", "target", "locate"]
VARIANTS = {
    "first": GROUPS,
    "new": GROUPS,
    "final": GROUPS,
    "compact": SCREEN,
    "split": SCREEN,
    "pair": ["change", "effect"],
    "diff": ["change", "effect"],
    "reverse": ["target"],
    "marks": ["target"],
    "tight": ["locate"],
    "score": ["speech"],
    "batch": ["effect"],
    "audit": ["target"],
}


def native(body, model):
    body["model"] = model
    parts = body["state"]
    for n, part in enumerate(parts[1:]):
        ref = f"ghost-crop-{n}-asset"
        assert ref not in parts[0]
        body.setdefault("assets", {})[ref] = dict(
            type="image", format="png", data_base64=part["image_url"]["url"].split(",")[1]
        )
        parts[n + 1] = ref


def collect(variants, indices, model):
    spend = 0
    direct = model != "openrouter"
    host, path, key = (
        ("api.typesafe.ai", "/v1/systemone", "TYPESAFE_API_KEY")
        if direct
        else ("openrouter.ai", "/api/v1/decisions", "OPENROUTER_API_KEY")
    )
    for variant in variants:
        for group in VARIANTS[variant]:
            cases = range(120, 144) if variant == "audit" else indices
            extra = range(96, 120) if indices == HOLD else range(72, 96)
            stress = group == "target" and variant in ("first", "final")
            for i in [*cases, *(extra if stress else [])]:
                body, truth = trial(group, i, "final" if variant == "audit" else variant)
                if model == "jev-1.13.0" and group == "locate":
                    del body["questions"]["location"]
                    del truth["location"]
                if i % 3 == 0:
                    client = http.client.HTTPSConnection(host, timeout=10)
                headers = {
                    "Authorization": "Bearer " + os.environ[key],
                    "Content-Type": "application/json",
                }
                cold = client.sock is None
                start = perf_counter()
                if direct:
                    native(body, model)
                    if "assets" in body:
                        headers["TypeSafe-Danger-Zone-Images"] = "true"
                client.request(
                    "POST", path, json.dumps(body, sort_keys=True, separators=(",", ":")), headers
                )
                r = client.getresponse()
                raw = r.read()
                ms = (perf_counter() - start) * 1000
                if i % 3 == 2:
                    client.close()
                if r.status != 200:
                    raise SystemExit(f"HTTP {r.status} on {variant} {i} {group}")
                data = json.loads(raw)
                cost = (
                    data["usage"]["input_tokens"] * 0.042 / 1e6 if direct else data["usage"]["cost"]
                )
                spend += cost
                if spend >= 0.50 or "error" in data:
                    raise SystemExit("Spend cap or provider error")
                print(
                    json.dumps(
                        [
                            variant,
                            i,
                            group,
                            ms,
                            cost,
                            truth,
                            data["answers"],
                            model,
                            cold,
                            data["model"],
                        ]
                    ),
                    flush=True,
                )


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--live", action="store_true")
    p.add_argument("--held", action="store_true")
    p.add_argument(
        "--model",
        default="jev-latest",
        choices=["jev-latest", "jev-preview", "jev-1.13.0", "openrouter"],
    )
    p.add_argument("variants", nargs="+", choices=list(VARIANTS))
    args = p.parse_args()
    if args.live:
        collect(args.variants, HOLD if args.held else TUNE, args.model)
