"""Run with --live only for generated cases. Never accept a path, URL or raw state."""

import argparse
import http.client
import json
import os
from time import perf_counter

from jev_cases import GROUPS, sample


def collect(groups=GROUPS):
    spend = 0
    for group in groups:
        for i in range(36):
            body, _ = sample(group, i)
            if i % 3 == 0:
                c = http.client.HTTPSConnection("openrouter.ai", timeout=8)
            cold = c.sock is None
            start = perf_counter()
            c.request(
                "POST",
                "/api/v1/decisions",
                json.dumps(body, sort_keys=True),
                {
                    "Authorization": "Bearer " + os.environ["OPENROUTER_API_KEY"],
                    "Content-Type": "application/json",
                },
            )
            r = c.getresponse()
            raw = r.read()
            elapsed = (perf_counter() - start) * 1000
            if r.status != 200:
                raise SystemExit(f"Stopped on HTTP {r.status} at {group} {i}")
            data = json.loads(raw)
            cost = data["usage"]["cost"]
            spend += cost
            if spend >= 1 or "error" in data:
                raise SystemExit("Stopped at spend cap or provider error")
            print(json.dumps([group, i, cold, elapsed, cost, data["answers"]]), flush=True)
            if i % 3 == 2:
                c.close()


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--live", action="store_true")
    if p.parse_args().live:
        collect()
