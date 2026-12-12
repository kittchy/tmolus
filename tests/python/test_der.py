"""evaluate で DER を選んだときの結果と、引数の誤りが例外になることを確かめる。"""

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
    score = tmolus.evaluate(REF, HYP, metrics=["der"])["der"]
    assert isinstance(score, tmolus.DerScore)
    assert (score.miss, score.false_alarm, score.confusion, score.total) == (2.0, 0.0, 2.0, 20.0)
    assert score.rate == pytest.approx(0.2)
    assert score.signature.startswith("DER | collar=0.00s(±0.00s) | overlap=include | tmolus ")


def test_collar_and_overlap() -> None:
    result = tmolus.evaluate(REF, HYP, metrics=["der"], der_collar_width=0.5, der_overlap="exclude")
    score = result["der"]
    assert (score.miss, score.confusion, score.total) == (1.75, 1.75, 19.0)
    assert score.signature.startswith("DER | collar=0.50s(±0.25s) | overlap=exclude")
    assert result.sessions[0]["der"]["total"] == 19.0
    assert result.to_dict()["metrics"]["der"]["confusion"] == 1.75
    assert "confusion" in str(result)


def test_der_with_text_metric() -> None:
    ref = [dict(seg, words="a") for seg in REF]
    hyp = [dict(seg, words="a") for seg in HYP]
    result = tmolus.evaluate(ref, hyp, metrics=["cpwer", "der"])
    assert isinstance(result["cpwer"], tmolus.Score)
    assert result["der"].rate == pytest.approx(0.2)


def test_invalid_arguments() -> None:
    with pytest.raises(tmolus.ConfigError):
        tmolus.evaluate(REF, HYP, metrics=["der"], der_collar_width=-1.0)
    with pytest.raises(tmolus.ConfigError):
        tmolus.evaluate(REF, HYP, metrics=["der"], der_overlap="skip")
    with pytest.raises(tmolus.ConfigError):
        tmolus.align(REF, HYP, metric="der")  # type: ignore[arg-type]
    no_time = [{"session_id": "s", "speaker": "A", "words": "a"}]
    with pytest.raises(tmolus.MissingKeyError):
        tmolus.evaluate(no_time, no_time, metrics=["der"])


def test_der_arguments_are_checked_only_for_der() -> None:
    ref = [dict(seg, words="a") for seg in REF]
    result = tmolus.evaluate(ref, ref, metrics=["wer"], der_collar_width=-1.0, der_overlap="skip")
    assert result["wer"].rate == 0.0
