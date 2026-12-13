"""evaluate、wer、cer の結果と、引数の誤りが例外になることを確かめる。"""

import json
import threading
from pathlib import Path

import pytest
import tmolus

REF = [
    {"session_id": "s1", "speaker": "A", "words": "今日は 晴れ"},
    {"session_id": "s2", "speaker": "B", "words": "はい"},
]
HYP = [
    {"session_id": "s1", "speaker": "A", "words": "今日わ 晴れ"},
    {"session_id": "s2", "speaker": "B", "words": "はい"},
]


def write(path: Path, segments: list[dict]) -> Path:
    path.write_text(json.dumps(segments, ensure_ascii=False), encoding="utf-8")
    return path


def test_prd_example(tmp_path: Path) -> None:
    """PRD 7 章の例のうち WER / CER の部分。"""
    ref = tmolus.load(write(tmp_path / "ref.seglst.json", REF))
    hyp = tmolus.load(write(tmp_path / "hyp.seglst.json", HYP))
    result = tmolus.evaluate(ref, hyp, metrics=["cer", "wer"], normalizer="nfkc")
    assert "cer" in str(result)
    assert result["cer"].rate == pytest.approx(1 / 7)
    assert result["cer"].signature.startswith("CER | tok=char | norm=nfkc | tmolus ")
    assert result["wer"].rate == pytest.approx(1 / 3)
    assert [s["session_id"] for s in result.sessions] == ["s1", "s2"]
    assert result.sessions[0]["cer"]["substitutions"] == 1
    assert result.sessions[1]["wer"]["errors"] == 0
    assert tmolus.cer("今日は晴れ", "今日わ晴れ").rate == pytest.approx(0.2)


def test_inputs_of_every_kind_give_same_counts(tmp_path: Path) -> None:
    ref_path = write(tmp_path / "ref.seglst.json", REF)
    hyp_path = write(tmp_path / "hyp.seglst.json", HYP)
    expected = tmolus.evaluate(REF, HYP, metrics=["cer"])["cer"]
    for ref, hyp in [
        (ref_path, hyp_path),
        (str(ref_path), str(hyp_path)),
        (tmolus.load(ref_path), HYP),
        (tuple(REF), tuple(HYP)),
    ]:
        score = tmolus.evaluate(ref, hyp, metrics=["cer"])["cer"]
        assert (score.n, score.errors) == (expected.n, expected.errors)


def test_dict_of_utterances() -> None:
    result = tmolus.evaluate(
        {"utt1": "a b c", "utt2": "d"}, {"utt1": "a x c", "utt2": "d"}, metrics=["wer"]
    )
    score = result["wer"]
    assert (score.n, score.substitutions, score.rate) == (4, 1, 0.25)
    assert result.sessions[0] == {
        "session_id": "utt1",
        "wer": {
            "rate": pytest.approx(1 / 3),
            "errors": 1,
            "n": 3,
            "substitutions": 1,
            "deletions": 0,
            "insertions": 0,
        },
    }


def test_to_dict_and_to_json() -> None:
    result = tmolus.evaluate({"u": "a b"}, {"u": "a"}, metrics=["wer"])
    d = result.to_dict()
    assert d["metrics"]["wer"]["deletions"] == 1
    assert d["metrics"]["wer"]["signature"] == result["wer"].signature
    assert d["sessions"] == result.sessions
    assert d["warnings"] == []
    assert json.loads(result.to_json()) == d
    with pytest.raises(KeyError):
        result["cer"]
    assert "wer" in result
    assert None not in result


def test_missing_hyp_session_is_warning() -> None:
    result = tmolus.evaluate({"a": "x", "b": "y"}, {"a": "x"}, metrics=["wer"])
    assert result["wer"].deletions == 1
    assert result.warnings == ["session `b` is missing in hyp; scored as empty"]


def test_empty_reference_rate_is_none() -> None:
    score = tmolus.wer("", "a b")
    assert score.rate is None
    assert score.insertions == 2


def test_cer_space() -> None:
    assert tmolus.cer("a b", "ab").errors == 0
    assert tmolus.cer("a b", "ab", cer_space="count").deletions == 1


def test_custom_normalizer() -> None:
    result = tmolus.evaluate({"u": "A b"}, {"u": "a B"}, metrics=["wer"], normalizer=str.lower)
    assert result["wer"].errors == 0
    assert "norm=custom" in result["wer"].signature
    assert tmolus.wer("A", "a", normalizer=str.lower).errors == 0


def test_list_of_texts_is_summed() -> None:
    score = tmolus.wer(["a b", "c"], ["a b", "x"])
    assert (score.n, score.errors) == (3, 1)


def test_tcpcer_dd_example() -> None:
    """DD 5.5 の計算例。時刻が 6 秒ずれた「きょうは」。"""
    ref = [{"session_id": "s", "speaker": "A", "start_time": 0, "end_time": 4, "words": "きょうは"}]
    hyp = [{"session_id": "s", "speaker": "A", "start_time": 6, "end_time": 8, "words": "きょうは"}]
    wide = tmolus.evaluate(ref, hyp, metrics=["cpcer", "tcpcer"], collar=5)
    assert wide["cpcer"].errors == 0
    assert (wide["tcpcer"].deletions, wide["tcpcer"].insertions) == (1, 1)
    assert "collar=5.0s" in wide["tcpcer"].signature
    assert wide.sessions[0]["tcpcer"]["assignment"] == {"A": "A"}
    narrow = tmolus.evaluate(ref, hyp, metrics=["tcpcer"], collar=1)
    assert narrow["tcpcer"].errors == 8
    alignments = tmolus.align(ref, hyp, metric="tcpcer", collar=1)
    assert [op["op"] for op in alignments[0].to_dict()["ops"]].count("del") == 4


def test_word_times_are_used_by_tcp(tmp_path: Path) -> None:
    """単語ごとの時刻を持つ ref では、推定でなく実測の区間で tcpWER を求める。"""
    hyp = [{"session_id": "s", "speaker": "A", "start_time": 1, "end_time": 3, "words": "b"}]
    estimated = [
        {"session_id": "s", "speaker": "A", "start_time": 0, "end_time": 4, "words": "a b"}
    ]
    measured = [
        {
            "session_id": "s",
            "speaker": "A",
            "start_time": [0, "3"],
            "end_time": [1, 4],
            "words": ["a", "B"],
        }
    ]
    by_estimate = tmolus.evaluate(estimated, hyp, metrics=["tcpwer"], collar=0.5)
    assert by_estimate["tcpwer"].errors == 1
    assert "timing=ref:segment,hyp:segment" in by_estimate["tcpwer"].signature
    by_word = tmolus.evaluate(
        measured, hyp, metrics=["tcpwer", "wer"], collar=0.5, normalizer=str.lower
    )
    assert (by_word["tcpwer"].deletions, by_word["tcpwer"].insertions) == (2, 1)
    assert "timing=ref:word,hyp:segment" in by_word["tcpwer"].signature
    # WER は単語をつないだ text で求める
    assert by_word["wer"].errors == 1
    path = tmp_path / "ref.json"
    path.write_text(json.dumps(measured))
    assert tmolus.load(path).to_list() == [
        {**measured[0], "start_time": [0.0, 3.0], "end_time": [1.0, 4.0]}
    ]


def test_errors() -> None:
    with pytest.raises(tmolus.ConfigError):
        tmolus.evaluate(REF, HYP, metrics=["tcpcer"])
    with pytest.raises(tmolus.ConfigError):
        tmolus.evaluate(REF, HYP, metrics=["tcpwer"], collar=-1.0)
    with pytest.raises(tmolus.ConfigError):
        tmolus.evaluate(REF, HYP, metrics=["wer"], collar=5)
    with pytest.raises(tmolus.ConfigError):
        tmolus.evaluate(REF, HYP, metrics=["bleu"])  # type: ignore[list-item]
    with pytest.raises(tmolus.ConfigError):
        tmolus.evaluate(REF, HYP, metrics=["wer", "wer"])
    with pytest.raises(tmolus.ConfigError):
        tmolus.evaluate(REF, HYP, metrics=[])
    with pytest.raises(tmolus.ConfigError):
        tmolus.evaluate(REF, HYP, metrics=["wer"], normalizer="upper")
    with pytest.raises(tmolus.ConfigError):
        tmolus.cer("a", "b", cer_space="all")  # type: ignore[arg-type]
    with pytest.raises(tmolus.ConfigError):
        tmolus.wer(["a"], ["a", "b"])
    with pytest.raises(tmolus.ConfigError):
        tmolus.wer("a", ["a"])
    with pytest.raises(tmolus.MissingKeyError):
        tmolus.evaluate([{"session_id": "s"}], HYP[:1], metrics=["wer"])
    with pytest.raises(tmolus.FormatError):
        tmolus.evaluate(REF, [{"session_id": "zz", "words": "a"}], metrics=["wer"])
    with pytest.raises(tmolus.FormatError):
        tmolus.evaluate([{"words": "a"}], HYP, metrics=["wer"])
    with pytest.raises(tmolus.FormatError):
        tmolus.evaluate([{"session_id": "s", "x": object()}], HYP, metrics=["wer"])
    with pytest.raises(tmolus.FormatError, match="wrap segments in a list"):
        tmolus.evaluate(REF[0], HYP, metrics=["wer"])  # type: ignore[arg-type]
    with pytest.raises(tmolus.FormatError):
        tmolus.evaluate({"u": 1}, HYP, metrics=["wer"])  # type: ignore[dict-item]
    with pytest.raises(TypeError):
        tmolus.evaluate(1, HYP, metrics=["wer"])  # type: ignore[arg-type]
    with pytest.raises(TypeError):
        tmolus.wer("a", "b", normalizer=lambda s: 1)  # type: ignore[arg-type, return-value]


def test_builtin_normalizers_combine() -> None:
    # 全角の WORLD
    ref, hyp = "Hello, \uff37\uff2f\uff32\uff2c\uff24.", "hello world"
    assert tmolus.wer(ref, hyp).errors == 2
    # 名前の順に依らず nfkc → lower → punct の順に適用し、signature もその順に出す
    score = tmolus.wer(ref, hyp, normalizer="punct,lower,nfkc")
    assert score.errors == 0
    assert "norm=nfkc+lower+punct" in score.signature
    assert "norm=lower" in tmolus.wer("A", "a", normalizer="lower").signature
    assert tmolus.wer("a.", "a", normalizer="punct").errors == 0
    # 今までの指定もそのまま使える
    assert "norm=nfkc" in tmolus.wer("\uff21", "A", normalizer="nfkc").signature
    assert "norm=none" in tmolus.wer("a", "a", normalizer="none").signature


@pytest.mark.parametrize("name", ["none,lower", "lower,", "", "nfkc, lower"])
def test_invalid_normalizer_names(name: str) -> None:
    with pytest.raises(tmolus.ConfigError):
        tmolus.wer("a", "a", normalizer=name)


def test_normalizer_exception_propagates() -> None:
    def boom(_: str) -> str:
        raise ValueError("boom")

    with pytest.raises(ValueError, match="boom"):
        tmolus.wer("a", "b", normalizer=boom)


def test_runs_in_threads() -> None:
    ref = {f"u{i}": "a b c d " * 200 for i in range(50)}
    hyp = {f"u{i}": "a x c d " * 200 for i in range(50)}
    rates: list[float | None] = []
    threads = [
        threading.Thread(
            target=lambda: rates.append(tmolus.evaluate(ref, hyp, metrics=["wer"])["wer"].rate)
        )
        for _ in range(4)
    ]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    assert rates == [pytest.approx(0.25)] * 4


def test_numeric_like_values_are_accepted() -> None:
    """numpy の数値のように int や float の部分型でない数も時刻に使える。"""

    class Seconds:
        def __init__(self, value: float) -> None:
            self.value = value

        def __float__(self) -> float:
            return self.value

    segs = [{"session_id": "s", "start_time": Seconds(0.5), "end_time": Seconds(1.0), "words": "a"}]
    assert tmolus.evaluate(segs, segs, metrics=["wer"])["wer"].errors == 0


def test_numpy_unsigned_integers_are_accepted() -> None:
    """numpy の uint64 も時刻に使える。"""
    np = pytest.importorskip("numpy")
    segs = [{"session_id": "s", "start_time": np.uint64(1), "end_time": np.uint64(2), "words": "a"}]
    assert tmolus.evaluate(segs, segs, metrics=["wer"])["wer"].errors == 0


@pytest.mark.parametrize("value", [2**64, -(2**63) - 1])
def test_index_integers_out_of_range_are_rejected(value: int) -> None:
    """__index__ を持つ数が i64 にも u64 にも収まらなければ、float に丸めず FormatError にする。"""

    class BigInt:
        def __index__(self) -> int:
            return value

        def __float__(self) -> float:
            return float(value)

    segs = [{"session_id": "s", "start_time": BigInt(), "words": "a"}]
    with pytest.raises(tmolus.FormatError, match="integer out of range"):
        tmolus.evaluate(segs, segs, metrics=["wer"])


def test_cp_metrics_assign_speakers() -> None:
    ref = [
        {"session_id": "s", "speaker": "A", "words": "a b"},
        {"session_id": "s", "speaker": "B", "words": "c"},
        {"session_id": "s", "speaker": "C", "words": "d"},
    ]
    hyp = [
        {"session_id": "s", "speaker": "x", "words": "c"},
        {"session_id": "s", "speaker": "y", "words": "a b"},
    ]
    result = tmolus.evaluate(ref, hyp, metrics=["wer", "cpwer", "cpcer"])
    cpwer = result["cpwer"]
    assert (cpwer.n, cpwer.deletions, cpwer.errors) == (4, 1, 1)
    assert cpwer.signature.startswith("cpWER | tok=word | norm=none | tmolus ")
    session = result.sessions[0]
    assert session["cpwer"]["assignment"] == {"A": "y", "B": "x"}
    assert session["cpwer"]["unmatched_ref"] == ["C"]
    assert session["cpwer"]["unmatched_hyp"] == []
    assert session["cpcer"]["assignment"] == {"A": "y", "B": "x"}
    assert "assignment" not in session["wer"]


def test_orc_metrics_assign_segments() -> None:
    """MeetEval 0.4.3 の orcwer の docstring の例。発話が 2 つの hyp の話者に割れる。"""
    ref = [
        {"session_id": "s", "speaker": "A", "words": "a"},
        {"session_id": "s", "speaker": "A", "words": ""},
        {"session_id": "s", "speaker": "B", "words": "c d"},
        {"session_id": "s", "speaker": "A", "words": "e"},
    ]
    hyp = [
        {"session_id": "s", "speaker": "x", "words": "a c"},
        {"session_id": "s", "speaker": "y", "words": "d e"},
    ]
    result = tmolus.evaluate(ref, hyp, metrics=["orcwer", "greedy-orcwer", "orccer"])
    orcwer = result["orcwer"]
    assert (orcwer.n, orcwer.errors, orcwer.insertions, orcwer.deletions) == (4, 2, 1, 1)
    assert orcwer.signature.startswith("orcWER | tok=word | norm=none | tmolus ")
    session = result.sessions[0]
    assert session["orcwer"]["segment_assignment"] == ["x", None, "x", "y"]
    assert "assignment" not in session["orcwer"]
    assert result["greedy-orcwer"].errors == 2
    assert result["greedy-orcwer"].signature.startswith("greedy-orcWER | ")


def test_cp_metrics_require_speaker() -> None:
    with pytest.raises(tmolus.MissingKeyError, match="speaker"):
        tmolus.evaluate({"u": "a"}, {"u": "a"}, metrics=["cpwer"])


BOOT_REF = {"u1": "a b c d", "u2": "a b", "u3": "a b c", "u4": "a"}
BOOT_HYP = {"u1": "a b c x", "u2": "a", "u3": "a b c", "u4": "b"}


def test_bootstrap_interval_is_reproducible() -> None:
    first = tmolus.evaluate(BOOT_REF, BOOT_HYP, metrics=["wer"], bootstrap=500, seed=3)
    again = tmolus.evaluate(BOOT_REF, BOOT_HYP, metrics=["wer"], bootstrap=500, seed=3)
    low, high = first["wer"].interval
    assert (low, high) == again["wer"].interval
    assert low <= first["wer"].rate <= high
    interval = first.to_dict()["metrics"]["wer"]["interval"]
    assert interval == {
        "low": low,
        "high": high,
        "confidence": 0.95,
        "resamples": 500,
        "seed": 3,
    }
    assert "ci: percentile bootstrap" in str(first)


def test_bootstrap_is_off_by_default() -> None:
    result = tmolus.evaluate(BOOT_REF, BOOT_HYP, metrics=["wer"])
    assert result["wer"].interval is None
    assert "interval" not in result.to_dict()["metrics"]["wer"]
    assert "ci" not in str(result)


def test_bootstrap_with_one_session_warns() -> None:
    result = tmolus.evaluate({"u": "a b"}, {"u": "a"}, metrics=["wer"], bootstrap=100)
    assert result["wer"].interval is None
    assert result.to_dict()["metrics"]["wer"]["interval"]["low"] is None
    assert any("at least 2 sessions" in w for w in result.warnings)


def test_bootstrap_equal_rates_give_zero_width() -> None:
    result = tmolus.evaluate(
        {"u1": "a b", "u2": "a b c d"},
        {"u1": "a x", "u2": "a b y z"},
        metrics=["wer"],
        bootstrap=100,
    )
    assert result["wer"].interval == (0.5, 0.5)


@pytest.mark.parametrize(
    "kwargs",
    [
        {"seed": 1},
        {"confidence": 0.9},
        {"bootstrap": 10, "confidence": 1.0},
        {"bootstrap": 0},
        {"bootstrap": 4294967295},
    ],
)
def test_bootstrap_argument_errors(kwargs: dict) -> None:
    with pytest.raises(tmolus.ConfigError):
        tmolus.evaluate(BOOT_REF, BOOT_HYP, metrics=["wer"], **kwargs)
