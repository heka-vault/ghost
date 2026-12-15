#!/usr/bin/env python3
"""Validate adaptive preferences and replay synthetic scenarios (issue #241).

Zero third-party dependencies. Mirrors the schema and state machine rules in
crates/ghostd/src/desktop/adaptive/{prefs,input,scan,feedback}.rs.
Adaptive input is voice only: no switch, dwell, eye-tracker or braille fixtures.
"""

from __future__ import annotations

import json
import math
import pathlib
import re
import sys
from typing import Any

HERE = pathlib.Path(__file__).resolve().parent
RESERVED_OPENINGS = {"write this", "write this down", "dictate this", "take a note"}
VALID_COMMANDS = {"next", "pick", "back", "stop", "pause_scan", "resume_scan"}
VALID_SOUNDS = {"pop", "hum", "hiss", "tongue_click"}
VALID_SOURCES = {"spoken_alias", "non_speech_sound"}
# Retired hardware settings an older adaptive.json may still carry; ignored on load.
LEGACY_TOP_LEVEL_KEYS = {"switch", "dwell", "eye_tracker"}
LEGACY_FEEDBACK_KEYS = {"braille", "braille_width"}
TOP_LEVEL_KEYS = {"version", "enabled", "aliases", "endpoint", "scan", "sounds", "feedback"}
FEEDBACK_KEYS = {
    "speech",
    "enlarged_text",
    "text_scale_pt",
    "high_contrast",
    "audible_cues",
    "cue_volume",
}


def normalize(text: str) -> str:
    tokens = [t for t in re.split(r"[^0-9a-zA-Z]+", text.lower()) if t]
    return " ".join(tokens)


def strip_address(words: str) -> str:
    parts = normalize(words).split()
    if len(parts) >= 2 and parts[0] in {"hey", "okay", "ok"} and parts[1] == "ghost":
        parts = parts[2:]
    elif parts and parts[0] == "ghost":
        parts = parts[1:]
    if parts and parts[0] == "please":
        parts = parts[1:]
    if parts and parts[-1] == "please":
        parts = parts[:-1]
    return " ".join(parts)


def validate_preferences(prefs: dict[str, Any]) -> None:
    unknown = set(prefs) - TOP_LEVEL_KEYS - LEGACY_TOP_LEVEL_KEYS
    assert not unknown, f"unknown top-level keys: {sorted(unknown)}"
    assert prefs["version"] == 1, f"bad version: {prefs['version']}"
    aliases = prefs["aliases"]
    assert aliases["stop"], "aliases.stop cannot be empty"
    seen: dict[str, str] = {}
    for cmd in VALID_COMMANDS:
        entries = aliases[cmd]
        assert len(entries) <= 16, f"too many aliases for {cmd}"
        for raw in entries:
            norm = normalize(raw)
            assert norm, f"empty alias in {cmd}"
            assert len(norm) <= 32, f"alias too long: {norm}"
            assert len(norm.split()) <= 3, f"alias too many words: {norm}"
            assert norm not in RESERVED_OPENINGS, f"reserved alias: {norm}"
            if norm == "stop":
                assert cmd == "stop", "stop cannot be reassigned"
            prev = seen.get(norm)
            assert prev in (None, cmd), f"alias collision on {norm}: {prev} vs {cmd}"
            seen[norm] = cmd

    ep = prefs["endpoint"]
    assert math.isfinite(ep["vad_start_secs"]) and 0.05 <= ep["vad_start_secs"] <= 2.0
    assert math.isfinite(ep["vad_stop_secs"]) and 0.20 <= ep["vad_stop_secs"] <= 10.0
    assert math.isfinite(ep["turn_grace_secs"]) and 0.0 <= ep["turn_grace_secs"] <= 15.0
    assert 200 <= ep["post_speech_guard_ms"] <= 5000
    assert 0.0 <= ep["background_speech_margin_db"] <= 30.0

    scan = prefs["scan"]
    assert 400 <= scan["pace_ms"] <= 10000
    assert 2 <= scan["group_size"] <= 10
    assert scan["grouping"] in {"fixed_size", "by_role"}
    assert 0 <= scan["max_idle_cycles"] <= 20

    snd = prefs["sounds"]
    assert 0.30 <= snd["min_confidence"] <= 0.99
    assert 80 <= snd["cooldown_ms"] <= 2000
    for k, v in snd["bindings"].items():
        assert k in VALID_SOUNDS, f"unknown sound {k}"
        assert v in VALID_COMMANDS, f"unknown command {v}"

    fb = prefs["feedback"]
    unknown = set(fb) - FEEDBACK_KEYS - LEGACY_FEEDBACK_KEYS
    assert not unknown, f"unknown feedback keys: {sorted(unknown)}"
    assert any(fb[c] for c in ("speech", "enlarged_text", "audible_cues"))
    assert 16 <= fb["text_scale_pt"] <= 64
    assert 0.05 <= fb["cue_volume"] <= 0.80


def check_example_has_no_retired_keys(prefs: dict[str, Any]) -> None:
    retired = (set(prefs) & LEGACY_TOP_LEVEL_KEYS) | (set(prefs["feedback"]) & LEGACY_FEEDBACK_KEYS)
    assert not retired, f"example preferences still carry retired hardware keys: {sorted(retired)}"


def check_legacy_preferences_still_validate(prefs: dict[str, Any]) -> None:
    legacy = json.loads(json.dumps(prefs))
    legacy["switch"] = {"mode": "step_single_switch", "hold_ms": 700}
    legacy["dwell"] = {"enabled": False}
    legacy["feedback"]["braille"] = True
    legacy["feedback"]["braille_width"] = 40
    validate_preferences(legacy)


class RefScanner:
    def __init__(self, group_size: int, confirm_item_pick: bool) -> None:
        self.group_size = group_size
        self.confirm = confirm_item_pick
        self.groups: list[list[dict[str, Any]]] = []
        self.phase = "idle"
        self.gi = 0
        self.ii = 0

    def offer(self, choices: list[dict[str, Any]]) -> None:
        self.groups = [
            choices[i : i + self.group_size] for i in range(0, len(choices), self.group_size)
        ]
        self.gi = 0
        self.ii = 0
        self.phase = "items" if len(self.groups) == 1 else "groups"

    def apply(self, cmd: str) -> tuple[str, dict[str, Any] | None]:
        if cmd == "stop":
            self.phase = "idle"
            return ("stopped", None)
        if self.phase == "groups":
            if cmd == "next":
                self.gi = (self.gi + 1) % len(self.groups)
                return ("updated", None)
            if cmd == "pick":
                self.ii = 0
                self.phase = "items"
                return ("entered", None)
            if cmd == "back":
                if self.gi > 0:
                    self.gi -= 1
                    return ("recovered", None)
                return ("go_back", None)
        elif self.phase == "items":
            items = self.groups[self.gi]
            if cmd == "next":
                self.ii = (self.ii + 1) % len(items)
                return ("updated", None)
            if cmd == "back":
                if len(self.groups) > 1:
                    self.phase = "groups"
                    return ("recovered", None)
                if self.ii > 0:
                    self.ii -= 1
                    return ("recovered", None)
                return ("go_back", None)
            if cmd == "pick":
                item = items[self.ii]
                if self.confirm:
                    self.phase = "confirming"
                    return ("confirming", item)
                self.phase = "idle"
                return ("activate", item)
        elif self.phase == "confirming":
            items = self.groups[self.gi]
            if cmd == "pick":
                item = items[self.ii]
                self.phase = "idle"
                return ("activate", item)
            if cmd == "back":
                self.phase = "items"
                return ("recovered", None)
            if cmd == "next":
                self.ii = (self.ii + 1) % len(items)
                self.phase = "items"
                return ("recovered", None)
        return ("noop", None)


def replay_scenarios(prefs: dict[str, Any], doc: dict[str, Any]) -> int:
    alias_map: dict[str, str] = {}
    for cmd, words in prefs["aliases"].items():
        for w in words:
            alias_map[normalize(w)] = cmd

    passed = 0
    for sc in doc["scenarios"]:
        sid = sc["id"]
        if sid in {"long-pauses-step-and-auto", "mistaken-group-and-item-recovery-with-one-back"}:
            scanner = RefScanner(sc["group_size"], sc["confirm_item_pick"])
            scanner.offer(sc["choices"])
            activated = None
            recovered = 0
            for ev in sc["events"]:
                assert ev["source"] in VALID_SOURCES, f"{sid}: unknown source {ev['source']}"
                kind, item = scanner.apply(ev["command"])
                if kind == "recovered":
                    recovered += 1
                elif kind == "activate" and item is not None:
                    activated = item["number"]
            assert activated == sc["expect_activated_number"], f"{sid}: got {activated}"
            assert recovered == sc["expect_recovered_count"], f"{sid}: recovered {recovered}"
        elif sid == "shared-background-speech":
            for u in sc["utterances"]:
                core = strip_address(u["words"])
                cmd = alias_map.get(core)
                if cmd is None:
                    actual = "reject"
                elif sc["operator_dbfs"] - u["level_dbfs"] > sc["margin_db"]:
                    actual = "reject"
                elif u["while_speaking"] and cmd != "stop":
                    actual = "reject"
                else:
                    actual = cmd
                assert actual == u["expect"], (
                    f"{sid}: {u['words']!r} expected {u['expect']} got {actual}"
                )
        elif sid == "synthetic-multi-step-voice-only":
            scanner = RefScanner(sc["group_size"], sc["confirm_item_pick"])
            stage_idx = 0
            scanner.offer(sc["stages"][0]["choices"])
            activated: list[int] = []
            recovered = 0
            stop_at = None
            for ev in sc["events"]:
                assert ev["source"] in VALID_SOURCES, f"{sid}: unknown source {ev['source']}"
                kind, item = scanner.apply(ev["command"])
                if kind == "recovered":
                    recovered += 1
                elif kind == "activate" and item is not None:
                    activated.append(item["number"])
                    stage_idx += 1
                    if stage_idx < len(sc["stages"]):
                        scanner.offer(sc["stages"][stage_idx]["choices"])
                elif kind == "stopped":
                    stop_at = ev["at_ms"]
            expected = [st["expect_activated_number"] for st in sc["stages"]]
            assert activated == expected, f"{sid}: expected {expected}, got {activated}"
            assert recovered == sc["expect_recovered_count"], f"{sid}: recovered {recovered}"
            assert stop_at == sc["expect_stop_ms"], f"{sid}: stop at {stop_at}"
        else:
            raise AssertionError(f"unhandled scenario {sid}")
        passed += 1
    return passed


def main() -> int:
    prefs = json.loads((HERE / "preferences.example.json").read_text(encoding="utf-8"))
    validate_preferences(prefs)
    check_example_has_no_retired_keys(prefs)
    check_legacy_preferences_still_validate(prefs)
    scenarios = json.loads((HERE / "scenarios.json").read_text(encoding="utf-8"))
    count = replay_scenarios(prefs, scenarios)
    print(
        f"PASS · preferences schema valid · {count}/{len(scenarios['scenarios'])}"
        " adaptive scenarios verified"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
