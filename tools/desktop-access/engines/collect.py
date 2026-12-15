"""Optional live timing of generated fixtures only. No workstation or action API."""

import argparse
import http.client
import json
import os
import signal
import time
from urllib.parse import urlsplit

from adapters import ENGINES, request, unique_keys
from cases import CASES
from replay import MAX_BYTES


def deadline(_signum, _frame):
    raise TimeoutError


def collect(engine, key):
    rows = {}
    # A single provider per run. Never follow redirects, retry or accept
    # caller-supplied prompts, image paths, destinations or tools.
    host = "api.openai.com" if engine == "terra" else "api.typesafe.ai"
    conn = http.client.HTTPSConnection(host, timeout=5)
    previous = signal.signal(signal.SIGALRM, deadline)
    try:
        for case in CASES:
            sample = request(engine, case)
            dest = urlsplit(sample["url"])
            if dest.scheme != "https" or dest.netloc != host:
                raise ValueError("unexpected provider")
            headers = dict(sample["headers"], Authorization=f"Bearer {key}")
            payload = json.dumps(sample["body"]).encode()
            row = {"observation": case.observation}
            start = time.perf_counter_ns()
            try:
                signal.setitimer(signal.ITIMER_REAL, 5)
                conn.request("POST", dest.path, payload, headers)
                reply = conn.getresponse()
                if reply.status != 200:
                    row["error"] = f"HTTP {reply.status}"
                    conn.close()
                else:
                    limit = MAX_BYTES // (2 * len(CASES))
                    body = reply.read(limit + 1)
                    if len(body) > limit:
                        raise ValueError("large response")
                    row["response"] = json.loads(body, object_pairs_hook=unique_keys)
            except (OSError, http.client.HTTPException, ValueError, RecursionError):
                row["error"] = "transport or response failure"
                conn.close()
            finally:
                signal.setitimer(signal.ITIMER_REAL, 0)
            row["elapsed_ms"] = (time.perf_counter_ns() - start) / 1e6
            rows[case.name] = row
            if "error" in row:
                break
    finally:
        signal.signal(signal.SIGALRM, previous)
        conn.close()
    return {engine: rows}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--live", required=True, choices=ENGINES)
    engine = parser.parse_args().live
    variable = "OPENAI_API_KEY" if engine == "terra" else "TYPESAFE_API_KEY"
    key = os.environ.get(variable)
    if not key:
        parser.error(f"{variable} is not configured")
    print(json.dumps(collect(engine, key)))
