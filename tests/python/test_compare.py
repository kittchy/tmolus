"""compare の差と信頼区間、警告、引数の誤りを確かめる。"""

import json

import pytest
import tmolus

REF = {"u1": "a b c d", "u2": "a b", "u3": "a b c", "u4": "a"}
HYP_A = {"u1": "a b x x", "u2": "a", "u3": "x b c", "u4": "b"}
HYP_B = {"u1": "a b c x", "u2": "a b", "u3": "a b c", "u4": "b"}


def test_difference_is_b_minus_a() -> None:
    comparison = tmolus.compare(REF, HYP_A, HYP_B, metrics=["wer"], seed=1)
    d = comparison["wer"]
    assert d.name == "wer"
    assert d.a.rate == pytest.approx(5 / 10)
    assert d.b.rate == pytest.approx(2 / 10)
    assert d.difference == pytest.approx(-3 / 10)
    low, high = d.interval
    assert low <= d.difference <= high
    assert d.a.interval is not None
    assert "wer" in comparison
    assert "ci: paired percentile bootstrap" in str(comparison)
    again = tmolus.compare(REF, HYP_A, HYP_B, metrics=["wer"], seed=1)
    assert again["wer"].interval == d.interval


def test_same_hyp_gives_zero_interval() -> None:
    d = tmolus.compare(REF, HYP_A, HYP_A, metrics=["wer"])["wer"]
    assert d.difference == 0.0
    assert d.interval == (0.0, 0.0)


def test_to_dict_and_to_json() -> None:
    comparison = tmolus.compare(REF, HYP_A, HYP_B, metrics=["wer", "cer"], bootstrap=200)
    data = comparison.to_dict()
    assert list(data["metrics"]) == ["wer", "cer"]
    wer = data["metrics"]["wer"]
    assert wer["interval"]["resamples"] == 200
    assert wer["a"]["errors"] == 5
    assert wer["b"]["errors"] == 2
    assert json.loads(comparison.to_json()) == data


def test_session_missing_in_one_hyp_warns() -> None:
    hyp_a = {k: v for k, v in HYP_A.items() if k != "u4"}
    comparison = tmolus.compare(REF, hyp_a, HYP_B, metrics=["wer"])
    assert any(w.startswith("hyp A: session `u4`") for w in comparison.warnings)
    assert not any(w.startswith("hyp B:") for w in comparison.warnings)


def test_one_session_has_no_interval() -> None:
    comparison = tmolus.compare({"u": "a b"}, {"u": "a"}, {"u": "a b"}, metrics=["wer"])
    assert comparison["wer"].interval is None
    assert any("at least 2 sessions" in w for w in comparison.warnings)


@pytest.mark.parametrize(
    "kwargs",
    [{"bootstrap": 0}, {"confidence": 1.0}, {"metrics": ["wer", "wer"]}],
)
def test_argument_errors(kwargs: dict) -> None:
    args = {"metrics": ["wer"], **kwargs}
    with pytest.raises(tmolus.ConfigError):
        tmolus.compare(REF, HYP_A, HYP_B, **args)
