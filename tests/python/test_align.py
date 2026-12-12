"""align の結果の形と、元の segment の位置に戻せることを確かめる。"""

import json

import pytest
import tmolus


def seg(speaker: str, start: float, words: str) -> dict:
    return {
        "session_id": "mtg-001",
        "speaker": speaker,
        "start_time": start,
        "end_time": start + 2.0,
        "words": words,
    }


# PRD 9 章の例。最後の発話は文字が合っているのに話者を取り違えている
REF = [
    seg("A", 12.3, "来週の定例は木曜に変更します"),
    seg("B", 15.1, "資料は明日までに共有しますね"),
    seg("A", 17.9, "はいお願いします"),
]
HYP = [
    seg("A", 12.3, "来週の定例は木曜日に変更します"),
    seg("B", 15.1, "資料は明日までに強要しますね"),
    seg("B", 17.9, "はいお願いします"),
]


def test_prd_example_cpcer() -> None:
    result = tmolus.align(REF, HYP, metric="cpcer")
    assert len(result) == 1
    a = result[0]
    assert (a.session_id, a.metric) == ("mtg-001", "cpcer")
    assert a.signature.startswith("cpCER | tok=char | norm=none | tmolus ")
    assert a.assignment == {"A": "A", "B": "B"}
    errors = [op for op in a.ops if op["op"] != "match"]
    assert errors[0] == {"op": "ins", "hyp": [0, 8], "hyp_token": "日"}
    assert errors[1] == {
        "op": "sub",
        "ref": [1, 8],
        "hyp": [1, 8],
        "ref_token": "共",
        "hyp_token": "強",
    }
    kinds = [op["op"] for op in a.ops]
    assert (kinds.count("sub"), kinds.count("del"), kinds.count("ins")) == (2, 8, 9)
    assert result.warnings == []


def test_positions_point_to_input_segments() -> None:
    # 入力の順と時刻の順が違っても、位置は入力の順の番号を指す
    ref = [seg("A", 3.0, "c d"), seg("A", 0.0, "a b")]
    hyp = [seg("A", 0.0, "a b c x")]
    a = tmolus.align(ref, hyp, metric="wer")[0]
    assert a.assignment is None
    assert a.ops == [
        {"op": "match", "ref": [1, 0], "hyp": [0, 0], "ref_token": "a", "hyp_token": "a"},
        {"op": "match", "ref": [1, 1], "hyp": [0, 1], "ref_token": "b", "hyp_token": "b"},
        {"op": "match", "ref": [0, 0], "hyp": [0, 2], "ref_token": "c", "hyp_token": "c"},
        {"op": "sub", "ref": [0, 1], "hyp": [0, 3], "ref_token": "d", "hyp_token": "x"},
    ]


def test_sequence_and_dict() -> None:
    result = tmolus.align({"u1": "a b", "u2": "c"}, {"u1": "a", "u2": "c"}, metric="wer")
    assert [a.session_id for a in result] == ["u1", "u2"]
    assert result[-1].session_id == "u2"
    with pytest.raises(IndexError):
        result[2]
    d = result.to_dict()
    assert d["warnings"] == []
    assert d["alignments"][0]["ops"][1] == {"op": "del", "ref": [0, 1], "ref_token": "b"}
    assert json.loads(result.to_json()) == d
    assert json.loads(result[0].to_json()) == result[0].to_dict()


def test_custom_normalizer_and_warnings() -> None:
    ref = [{"session_id": "a", "words": "A b"}, {"session_id": "z", "words": "x"}]
    hyp = [{"session_id": "a", "words": "a b"}]
    result = tmolus.align(ref, hyp, metric="wer", normalizer=str.lower)
    assert result[0].signature.split(" | ")[2] == "norm=custom"
    assert all(op["op"] == "match" for op in result[0].ops)
    assert result[0].ops[0]["ref_token"] == "a"
    assert len(result.warnings) == 1
    assert "`z`" in result.warnings[0]


def test_errors() -> None:
    with pytest.raises(tmolus.ConfigError):
        tmolus.align(REF, HYP, metric="der")  # type: ignore[arg-type]
    with pytest.raises(tmolus.ConfigError):
        tmolus.align(REF, HYP, metric="nope")  # type: ignore[arg-type]
    no_speaker = [{"session_id": "s", "words": "a"}]
    with pytest.raises(tmolus.MissingKeyError):
        tmolus.align(no_speaker, no_speaker, metric="cpwer")
