#!/usr/bin/env python3
"""Offline regression test for the Stage S2 T3->T4 pause gate.

Runs a real-monotonic-time offline smoke (no time.sleep mocking) and verifies both
the runner's recorded pause timing and the actual proxy-event wall-timestamp gap.
"""
from __future__ import annotations

import json
import re
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import run_s2  # noqa: E402


_TURN_RE = re.compile(r"_t(\d+)_")


def _event_turn(ev: dict) -> int | None:
    tid = ev.get("trial_id")
    if not isinstance(tid, str):
        return None
    m = _TURN_RE.search(tid)
    return int(m.group(1)) if m else None


def test_verify_pause_elapsed_negative() -> None:
    assert run_s2.verify_pause_elapsed(360.0, 0.1) is False
    assert run_s2.verify_pause_elapsed(1.2, 0.2) is False
    assert run_s2.verify_pause_elapsed(1.2, 0.69) is False
    assert run_s2.verify_pause_elapsed(0.0, 0.0) is False
    assert run_s2.verify_pause_elapsed(1.2, float("nan")) is False
    assert run_s2.verify_pause_elapsed(1.2, 0.7) is True
    assert run_s2.verify_pause_elapsed(1.2, 1.2) is True


def test_offline_smoke_pause_real_monotonic() -> None:
    with tempfile.TemporaryDirectory(prefix="s2_pause_test_") as tmp:
        out_dir = Path(tmp)
        report = run_s2.run_s2(
            out_dir,
            offline_smoke=True,
            max_conversations=1,
            pause_seconds=1.2,
            idle_seconds=0.0,
        )

        assert report["stage_passed"] is True, report.get("abort_reason")
        pauses = report["turn3_to_turn4_pauses"]
        assert len(pauses) == 1, pauses
        rec = pauses[0]
        assert rec["target_pause_s"] == 1.2, rec
        assert rec["pause_verified"] is True, rec
        assert rec["measured_t3_to_t4_elapsed_s"] >= 1.15, rec
        assert rec["sleep_duration_s"] >= 1.15, rec
        assert "elapsed" in rec["verification_scope"].lower()
        assert "cache expiry" in rec["verification_scope"].lower()
        assert "elapsed" in report["turn3_to_turn4_pause_verification_caveat"].lower()
        assert "cache expiry" in report["turn3_to_turn4_pause_verification_caveat"].lower()

        # Independent check from proxy event wall timestamps.
        events = []
        for line in (out_dir / "s2_proxy_events.jsonl").read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if line:
                events.append(json.loads(line))
        t3_ts = [
            float(ev["timestamp"])
            for ev in events
            if _event_turn(ev) == 3 and isinstance(ev.get("timestamp"), (int, float))
        ]
        t4_ts = [
            float(ev["timestamp"])
            for ev in events
            if _event_turn(ev) == 4 and isinstance(ev.get("timestamp"), (int, float))
        ]
        assert t3_ts, "no T3 proxy events recorded"
        assert t4_ts, "no T4 proxy events recorded"
        wall_gap = min(t4_ts) - max(t3_ts)
        assert wall_gap >= 1.1, f"proxy-event T3->T4 wall gap too short: {wall_gap:.3f}s"
        return {
            "stage_passed": report["stage_passed"],
            "pause_record": rec,
            "proxy_event_t3_to_t4_gap_s": round(wall_gap, 3),
            "t3_event_count": len(t3_ts),
            "t4_event_count": len(t4_ts),
        }


def main() -> int:
    test_verify_pause_elapsed_negative()
    result = test_offline_smoke_pause_real_monotonic()
    print(json.dumps({"ok": True, **result}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
