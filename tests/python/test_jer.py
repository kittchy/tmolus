"""evaluate で JER を選んだときの結果を確かめる。"""

import pytest
import tmolus

# DD 5.6 の計算例。ref は A が 0〜10 秒、B が 10〜20 秒。hyp は X が 0〜12 秒、Y が 12〜18 秒
REF = [
    {"session_id": "s", "speaker": "A", "start_time": 0.0, "end_time": 10.0},
    {"session_id": "s", "speaker": "B", "start_time": 10.0, "end_time": 20.0},
]
HYP = [
    {"session_id": "s", "speaker": "X", "start_time": 0.0, "end_time": 12.0},
    {"session_id": "s", "speaker": "Y", "start_time": 12.0, "end_time": 18.0},
]


def test_dd_example() -> None:
    result = tmolus.evaluate(REF, HYP, metrics=["der", "jer"])
    score = result["jer"]
    assert isinstance(score, tmolus.JerScore)
    # A と X は誤り 2 秒 / 和 12 秒、B と Y は誤り 4 秒 / 和 10 秒
    assert score.rate == pytest.approx((2 / 12 + 4 / 10) / 2)
    assert score.speaker_count == 2
    assert score.signature.startswith("JER | collar=0.00s(±0.00s) | overlap=include")
    speakers = result.sessions[0]["jer"]["speakers"]
    assert speakers[0] == {
        "reference": "A",
        "hypothesis": "X",
        "rate": pytest.approx(2 / 12),
        "intersection": 10.0,
        "union": 12.0,
    }
    assert "speaker_count" in result.to_dict()["metrics"]["jer"]
    assert "speakers" in str(result)


def test_der_arguments_apply_to_jer() -> None:
    uem = {"s": [(0.0, 10.0)]}
    score = tmolus.evaluate(REF, HYP, metrics=["jer"], uem=uem)["jer"]
    assert score.speaker_count == 1
    assert score.rate == pytest.approx(0.0)
    with pytest.raises(tmolus.ConfigError):
        tmolus.evaluate(REF, HYP, metrics=["jer"], der_collar_width=-1.0)
