#!/usr/bin/env python3
"""Helpers for running Ghost desktop scenarios from recorded human WAV speech.

The operator records utterances into a private folder outside the repository
and passes its path via ``GHOST_E2E_AUDIO_DIR``. This module never touches the
microphone or writes audio; it only lists expected filenames and validates
existing WAV files (format, duration, non-silence) before a run.
"""

from __future__ import annotations

import argparse
import json
import struct
import sys
import wave
from pathlib import Path

E2E = Path(__file__).resolve().parent
if str(E2E) not in sys.path:
    sys.path.insert(0, str(E2E))
import score  # noqa: E402


def expected_rel_path(
    scenario: str,
    step_index: int,
    *,
    recover: bool = False,
    utt_index: int = 0,
    total_utts: int = 1,
) -> Path:
    """Canonical relative path inside GHOST_E2E_AUDIO_DIR for one utterance."""
    kind = "-recover" if recover else ""
    if total_utts <= 1 and utt_index == 0:
        return Path(scenario) / f"step-{step_index:02d}{kind}.wav"
    return Path(scenario) / f"step-{step_index:02d}{kind}-{utt_index + 1:02d}.wav"


def resolve_wav(
    audio_dir: Path,
    scenario: str,
    step_index: int,
    *,
    recover: bool = False,
    utt_index: int = 0,
    text: str = "",
) -> Path | None:
    """Resolve a recorded WAV file matching the Rust e2e driver's exact lookup order."""
    audio_dir = Path(audio_dir)
    manifest_path = audio_dir / "manifest.json"
    if manifest_path.is_file():
        try:
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            manifest = {}
        kind = "-recover" if recover else ""
        key_full = f"{scenario}/step-{step_index:02d}{kind}-{utt_index + 1:02d}"
        key_short = f"{scenario}/step-{step_index:02d}{kind}"
        steps = manifest.get("steps")
        if isinstance(steps, dict):
            for k in (key_full, key_short):
                if k == key_short and utt_index > 0:
                    continue
                rel = steps.get(k)
                if isinstance(rel, str):
                    cand = audio_dir / rel
                    if cand.is_file():
                        return cand
        utterances = manifest.get("utterances")
        if isinstance(utterances, dict) and text in utterances:
            rel = utterances[text]
            if isinstance(rel, str):
                cand = audio_dir / rel
                if cand.is_file():
                    return cand

    kind = "-recover" if recover else ""
    scen_dir = audio_dir / scenario
    full = scen_dir / f"step-{step_index:02d}{kind}-{utt_index + 1:02d}.wav"
    if full.is_file():
        return full
    if utt_index == 0:
        short = scen_dir / f"step-{step_index:02d}{kind}.wav"
        if short.is_file():
            return short
    return None


def inspect_wav(path: Path) -> dict:
    """Validate a recorded WAV file without playing or modifying it."""
    path = Path(path)
    try:
        with wave.open(str(path), "rb") as wf:
            channels = wf.getnchannels()
            sampwidth = wf.getsampwidth()
            framerate = wf.getframerate()
            nframes = wf.getnframes()
            raw = wf.readframes(min(nframes, framerate * 60))
    except (OSError, wave.Error) as exc:
        return {"ok": False, "path": str(path), "error": str(exc)}

    duration_s = nframes / framerate if framerate else 0.0
    if sampwidth != 2:
        return {
            "ok": False,
            "path": str(path),
            "error": f"expected 16-bit PCM WAV (got {sampwidth * 8}-bit)",
            "sample_rate": framerate,
            "channels": channels,
            "duration_s": round(duration_s, 3),
        }
    peak = 0
    if raw:
        samples = struct.unpack(f"<{len(raw) // 2}h", raw)
        peak = max(abs(s) for s in samples)
    ok = nframes > 0 and duration_s >= 0.15 and peak > 600
    err = ""
    if nframes == 0 or duration_s < 0.15:
        err = "recording shorter than 0.15s"
    elif peak <= 600:
        err = "recording appears silent (peak <= 600)"
    return {
        "ok": ok,
        "path": str(path),
        "sample_rate": framerate,
        "channels": channels,
        "duration_s": round(duration_s, 3),
        "peak": peak,
        **({"error": err} if err else {}),
    }


def iter_utterances(scenario_names=None, include_heldout=False):
    """Yield utterance specs for selected scenarios (or all public scenarios)."""
    paths = score.scenario_files(include_heldout=include_heldout)
    wanted = set(scenario_names or [])
    for path in paths:
        scen = score.load(path)
        name = scen["name"]
        if wanted and name not in wanted:
            continue
        for step_idx, step in enumerate(scen.get("step", []), 1):
            for recover, key in ((False, "say"), (True, "recover")):
                lines = list(step.get(key) or [])
                for utt_idx, text in enumerate(lines):
                    yield {
                        "scenario": name,
                        "step": step_idx,
                        "recover": recover,
                        "utt_index": utt_idx,
                        "total_utts": len(lines),
                        "text": text,
                        "rel_path": str(
                            expected_rel_path(
                                name,
                                step_idx,
                                recover=recover,
                                utt_index=utt_idx,
                                total_utts=len(lines),
                            )
                        ),
                    }


def check_folder(audio_dir: Path, scenario_names=None, include_heldout=False) -> dict:
    """Check which utterances have valid recorded WAVs in ``audio_dir``."""
    found = []
    missing = []
    invalid = []
    for item in iter_utterances(scenario_names, include_heldout=include_heldout):
        wav = resolve_wav(
            audio_dir,
            item["scenario"],
            item["step"],
            recover=item["recover"],
            utt_index=item["utt_index"],
            text=item["text"],
        )
        if wav is None:
            missing.append(item)
            continue
        info = inspect_wav(wav)
        row = {**item, "resolved": str(wav), **info}
        if info["ok"]:
            found.append(row)
        else:
            invalid.append(row)
    return {
        "audio_dir": str(audio_dir),
        "total": len(found) + len(missing) + len(invalid),
        "found": len(found),
        "missing": len(missing),
        "invalid": len(invalid),
        "missing_items": missing,
        "invalid_items": invalid,
    }


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="cmd", required=True)

    ls = sub.add_parser("list", help="List expected WAV paths for scenarios")
    ls.add_argument("--scenario", action="append", default=[])
    ls.add_argument("--include-heldout", action="store_true")

    chk = sub.add_parser("check", help="Validate an existing recorded-speech folder")
    chk.add_argument("audio_dir", type=Path)
    chk.add_argument("--scenario", action="append", default=[])
    chk.add_argument("--include-heldout", action="store_true")
    chk.add_argument("--json", action="store_true")

    args = parser.parse_args(argv)
    if args.cmd == "list":
        for item in iter_utterances(args.scenario, include_heldout=args.include_heldout):
            tag = " [recover]" if item["recover"] else ""
            print(f"{item['rel_path']}\t{item['text']}{tag}")
        return 0

    report = check_folder(args.audio_dir, args.scenario, include_heldout=args.include_heldout)
    if args.json:
        print(json.dumps(report, indent=2, ensure_ascii=False))
    else:
        print(
            f"{report['found']}/{report['total']} utterances ready"
            f" ({report['missing']} missing, {report['invalid']} invalid)"
        )
        for item in report["invalid_items"]:
            print(f"INVALID {item['resolved']}: {item.get('error', 'unknown')}")
        for item in report["missing_items"][:25]:
            print(f"MISSING {item['rel_path']}  ->  {item['text']}")
    return 0 if report["invalid"] == 0 and report["missing"] == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
