"""tmolus.load で file を読み、検証の error が例外になることを確かめる。"""

import json
from pathlib import Path

import pytest
import tmolus

SEGMENTS = [
    {
        "session_id": "s1",
        "speaker": "A",
        "start_time": 0.0,
        "end_time": 1.5,
        "words": "今日は 晴れ",
        "labels": {"emotion": "joy"},
        "audio_path": "s1.wav",
    },
    {"session_id": "s2", "speaker": "B", "start_time": 2, "end_time": 3, "words": "はい"},
]


def write_seglst(path: Path, segments: list[dict]) -> Path:
    path.write_text(json.dumps(segments, ensure_ascii=False), encoding="utf-8")
    return path


def test_load_seglst(tmp_path: Path) -> None:
    segs = tmolus.load(write_seglst(tmp_path / "ref.seglst.json", SEGMENTS))
    assert isinstance(segs, tmolus.Segments)
    assert len(segs) == 2
    assert repr(segs) == "Segments(segments=2, sessions=2)"
    assert segs.to_list() == SEGMENTS


def test_load_jsonl_accepts_str_path(tmp_path: Path) -> None:
    path = tmp_path / "hyp.jsonl"
    path.write_text("\n".join(json.dumps(s) for s in SEGMENTS), encoding="utf-8")
    assert tmolus.load(str(path)).to_list() == SEGMENTS


def test_format_overrides_extension(tmp_path: Path) -> None:
    path = write_seglst(tmp_path / "ref.txt", SEGMENTS)
    with pytest.raises(tmolus.FormatError):
        tmolus.load(path)
    assert len(tmolus.load(path, format="seglst")) == 2


def test_load_lhotse_needs_format(tmp_path: Path) -> None:
    supervision = {
        "id": "s1-0",
        "recording_id": "s1",
        "start": 0.1,
        "duration": 0.2,
        "channel": 0,
        "text": "今日は 晴れ",
        "speaker": "A",
        "alignment": {"word": [["今日は", 0.1, 0.1, 1.0]]},
    }
    path = tmp_path / "supervisions.jsonl"
    path.write_text(json.dumps(supervision, ensure_ascii=False) + "\n", encoding="utf-8")
    with pytest.raises(tmolus.FormatError, match="lhotse"):
        tmolus.load(path)
    assert tmolus.load(path, format="lhotse").to_list() == [
        {
            "session_id": "s1",
            "speaker": "A",
            "start_time": 0.1,
            "end_time": 0.3,
            "words": "今日は 晴れ",
            "id": "s1-0",
            "channel": 0,
            "alignment": {"word": [["今日は", 0.1, 0.1, 1.0]]},
        }
    ]


def test_unknown_format_is_config_error(tmp_path: Path) -> None:
    path = write_seglst(tmp_path / "ref.seglst.json", SEGMENTS)
    with pytest.raises(tmolus.ConfigError):
        tmolus.load(path, format="json")  # type: ignore[arg-type]


def test_gzip_is_format_error_even_with_format(tmp_path: Path) -> None:
    path = tmp_path / "ref.jsonl.gz"
    path.write_bytes(b"")
    with pytest.raises(tmolus.FormatError, match="decompress"):
        tmolus.load(path, format="lhotse")


def test_stm_rttm_ctm_are_loaded(tmp_path: Path) -> None:
    stm = tmp_path / "ref.stm"
    stm.write_text(";; note\ns 1 A 0.5 1.25 hello world\n", encoding="utf-8")
    rttm = tmp_path / "ref.rttm"
    rttm.write_text("SPEAKER s 1 0.5 0.75 <NA> <NA> A <NA> <NA>\n", encoding="utf-8")
    ctm = tmp_path / "spk1.ctm"
    ctm.write_text("s 1 0.5 0.75 hello 0.9\n", encoding="utf-8")
    assert tmolus.load(stm).to_list() == [
        {
            "session_id": "s",
            "speaker": "A",
            "start_time": 0.5,
            "end_time": 1.25,
            "words": "hello world",
            "channel": "1",
        }
    ]
    assert tmolus.load(rttm).to_list() == [
        {"session_id": "s", "speaker": "A", "start_time": 0.5, "end_time": 1.25}
    ]
    assert tmolus.load(ctm).to_list()[0]["speaker"] == "spk1"


def test_skipped_rttm_lines_are_warned(tmp_path: Path) -> None:
    rttm = tmp_path / "hyp.rttm"
    rttm.write_text(
        "SPKR-INFO s 1 <NA> <NA> <NA> unknown A <NA> <NA>\nSPEAKER s 1 0 1 <NA> <NA> A <NA> <NA>\n",
        encoding="utf-8",
    )
    segments = tmolus.load(rttm)
    assert len(segments) == 1
    assert len(segments.warnings) == 1
    assert "skipped 1 RTTM line(s)" in segments.warnings[0]


def test_stm_label_lines_are_warned(tmp_path: Path) -> None:
    stm = tmp_path / "ref.stm"
    stm.write_text("s 1 A 0 1 <o,f0,male> hello\n", encoding="utf-8")
    segments = tmolus.load(stm)
    assert segments.to_list()[0]["words"] == "<o,f0,male> hello"
    assert "1 STM line(s)" in segments.warnings[0]
    result = tmolus.evaluate(segments, [{"session_id": "s", "words": "hello"}], metrics=["wer"])
    assert any("STM line(s)" in w for w in result.warnings)


def test_rttm_cannot_be_scored_with_text_metrics(tmp_path: Path) -> None:
    rttm = tmp_path / "hyp.rttm"
    rttm.write_text("SPEAKER s 1 0 1 <NA> <NA> A <NA> <NA>\n", encoding="utf-8")
    with pytest.raises(tmolus.MissingKeyError):
        tmolus.evaluate({"s": "a"}, rttm, metrics=["wer"])


def test_missing_file_is_format_error(tmp_path: Path) -> None:
    with pytest.raises(tmolus.FormatError):
        tmolus.load(tmp_path / "none.seglst.json")


def test_end_before_start_is_format_error(tmp_path: Path) -> None:
    bad = [{"session_id": "s", "start_time": 2.0, "end_time": 1.0}]
    with pytest.raises(tmolus.FormatError, match="before start_time"):
        tmolus.load(write_seglst(tmp_path / "bad.seglst.json", bad))


def test_too_many_speakers_is_format_error(tmp_path: Path) -> None:
    bad = [{"session_id": "s", "speaker": f"spk{i}"} for i in range(21)]
    with pytest.raises(tmolus.FormatError, match="more than 20"):
        tmolus.load(write_seglst(tmp_path / "bad.seglst.json", bad))


def test_speaker_overlap_is_not_error(tmp_path: Path) -> None:
    segs = [
        {"session_id": "s", "speaker": "A", "start_time": 0, "end_time": 2},
        {"session_id": "s", "speaker": "A", "start_time": 1, "end_time": 3},
    ]
    assert len(tmolus.load(write_seglst(tmp_path / "ok.seglst.json", segs))) == 2
