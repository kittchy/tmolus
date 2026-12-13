"""report が、結果の JSON を埋め込んだ HTML を返すことを確かめる。"""

import json
import re

import pytest
import tmolus


def seg(speaker: str, start: float, words: str) -> dict:
    return {
        "session_id": "mtg-001",
        "speaker": speaker,
        "start_time": start,
        "end_time": start + 2.0,
        "words": words,
        "audio_path": "audio/mtg-001.wav",
    }


REF = [seg("A", 0.0, "資料を共有します"), seg("B", 3.0, "はい")]
HYP = [seg("x", 0.0, "資料を強要します"), seg("y", 3.0, "はい")]


def embedded(html: str) -> dict:
    match = re.search(
        r'<script type="application/json" id="tmolus-data">(.*?)</script>', html, re.S
    )
    assert match is not None
    return json.loads(match.group(1))


def test_report_embeds_alignment_and_confusions() -> None:
    html = tmolus.report(REF, HYP, metric="cpcer", title="定例")
    assert html.startswith("<!DOCTYPE html>")
    data = embedded(html)
    assert data["schema"] == 1
    assert data["language"] == "en"
    assert data["title"] == "定例"
    assert data["total"]["substitutions"] == 2
    assert data["confusions"] == [{"ref": "共有", "hyp": "強要", "count": 1}]
    session = data["sessions"][0]
    assert session["alignment"] == tmolus.align(REF, HYP, metric="cpcer")[0].to_dict()
    assert session["segments"]["ref"][0]["extra"] == {"audio_path": "audio/mtg-001.wav"}


def test_report_needs_an_alignment_metric() -> None:
    with pytest.raises(tmolus.ConfigError):
        tmolus.report(REF, HYP, metric="der")  # type: ignore[arg-type]


def test_report_language() -> None:
    assert embedded(tmolus.report(REF, HYP, metric="cpcer", language="ja"))["language"] == "ja"
    with pytest.raises(tmolus.ConfigError):
        tmolus.report(REF, HYP, metric="cpcer", language="fr")  # type: ignore[arg-type]


def test_report_compares_two_hyps() -> None:
    hyp_b = [seg("x", 0.0, "資料を共有します"), seg("y", 3.0, "かい")]
    data = embedded(tmolus.report(REF, HYP, metric="cpcer", hyp_b=hyp_b))
    comparison = data["comparison"]
    assert comparison["total_b"]["substitutions"] == 1
    assert comparison["confusions_b"] == [{"ref": "は", "hyp": "か", "count": 1}]
    assert comparison["difference"] < 0
    assert comparison["interval"]["resamples"] == 1000
    session = data["sessions"][0]
    assert session["b"]["alignment"] == tmolus.align(REF, hyp_b, metric="cpcer")[0].to_dict()
    rows = session["rows"]
    assert [len(r["a_only"]) > 0 for r in rows] == [True, False]
    assert [len(r["b_only"]) > 0 for r in rows] == [False, True]


def test_report_der_timeline() -> None:
    session = embedded(tmolus.report(REF, HYP, metric="cpcer"))["sessions"][0]
    assert session["der"]["assignment"] == {"A": "x", "B": "y"}
    assert session["der"]["score"]["rate"] == 0.0
    data = embedded(
        tmolus.report(REF, HYP, metric="cpcer", der_collar_width=1.0, uem={"mtg-001": [(0.0, 4.0)]})
    )
    assert "uem=given" in data["der"]["signature"]
    kinds = {r["kind"] for r in data["sessions"][0]["der"]["regions"]}
    assert kinds == {"excluded"}
    with pytest.raises(tmolus.ConfigError):
        tmolus.report(REF, HYP, metric="cpcer", der_overlap="all")  # type: ignore[arg-type]


def test_report_without_times_has_no_timeline() -> None:
    ref = [{"session_id": "m", "words": "はい"}]
    data = embedded(tmolus.report(ref, ref, metric="cer"))
    assert data["der"] is None
    assert data["sessions"][0]["der"] is None
