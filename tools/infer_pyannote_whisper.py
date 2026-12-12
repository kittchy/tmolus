# /// script
# requires-python = ">=3.12"
# dependencies = ["pyannote.audio==4.2.0", "faster-whisper==1.2.1"]
# ///
"""pyannote と Whisper で話者つきの書き起こしを推論し、仮説を SegLST と RTTM で書き出す。

pyannote/speaker-diarization-community-1 で話者分離し、faster-whisper の単語時刻を
重なりの長い話者に割り当てる。GPU が無くても CPU で動く。

使い方:
    HF_TOKEN=... uv run tools/infer_pyannote_whisper.py \\
        data/ami/ES2004a/ES2004a.Mix-Headset.wav \\
        --session-id ES2004a --out data/ami/ES2004a/pyannote_whisper

pyannote のモデルは gated なので、Hugging Face で利用条件に同意し、token を渡す。
"""

import argparse
import json
import os
from pathlib import Path

DIARIZATION_MODEL = "pyannote/speaker-diarization-community-1"
# 同じ話者の単語どうしがこの秒数より離れたら、別の segment に分ける
MAX_GAP = 1.0


def diarize(audio: Path, token: str | None, device: str) -> dict:
    """話者分離を実行し、重なりあり・重なりなしの区間を返す。"""
    import torch
    from pyannote.audio import Pipeline

    pipeline = Pipeline.from_pretrained(DIARIZATION_MODEL, token=token)
    if device != "cpu":
        pipeline.to(torch.device(device))
    return pipeline(str(audio)).serialize()


def transcribe(audio: Path, model: str, language: str, device: str) -> list[dict]:
    """faster-whisper で書き起こし、単語ごとの開始・終了・文字列を返す。"""
    from faster_whisper import WhisperModel

    compute_type = "int8" if device == "cpu" else "float16"
    whisper = WhisperModel(model, device=device, compute_type=compute_type)
    segments, _ = whisper.transcribe(str(audio), language=language, word_timestamps=True)
    return [
        {"start": w.start, "end": w.end, "word": w.word.strip()}
        for seg in segments
        for w in seg.words or []
        if w.word.strip()
    ]


def speaker_of(word: dict, turns: list[dict]) -> str:
    """単語と最も長く重なる話者を返す。重ならなければ最も近い区間の話者を返す。"""

    def overlap(t: dict) -> float:
        return min(word["end"], t["end"]) - max(word["start"], t["start"])

    return max(turns, key=overlap)["speaker"]


def group_words(session_id: str, words: list[dict], turns: list[dict]) -> list[dict]:
    """同じ話者が続く単語をまとめ、SegLST の segment にする。"""
    if words and not turns:
        raise SystemExit("書き起こしに単語があるのに、話者分離が区間を 1 つも返しませんでした")
    segments: list[dict] = []
    for w in words:
        spk = speaker_of(w, turns)
        last = segments[-1] if segments else None
        if last and last["speaker"] == spk and w["start"] - last["end_time"] <= MAX_GAP:
            last["end_time"] = round(w["end"], 3)
            last["words"] += " " + w["word"]
            continue
        segments.append(
            {
                "session_id": session_id,
                "speaker": spk,
                "start_time": round(w["start"], 3),
                "end_time": round(w["end"], 3),
                "words": w["word"],
            }
        )
    return segments


def write_rttm(session_id: str, turns: list[dict], dest: Path) -> None:
    """話者分離の区間を RTTM で書く。"""
    lines = [
        f"SPEAKER {session_id} 1 {t['start']:.3f} {t['end'] - t['start']:.3f} "
        f"<NA> <NA> {t['speaker']} <NA> <NA>"
        for t in turns
    ]
    dest.write_text("\n".join(lines) + "\n")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("audio", type=Path)
    parser.add_argument("--session-id", required=True)
    parser.add_argument("--out", type=Path, required=True, help="出力ファイルの接頭辞")
    parser.add_argument("--whisper-model", default="large-v3")
    parser.add_argument("--language", default="en")
    parser.add_argument("--device", default="cpu", help="cpu または cuda")
    args = parser.parse_args()

    diar = diarize(args.audio, os.environ.get("HF_TOKEN"), args.device)
    words = transcribe(args.audio, args.whisper_model, args.language, args.device)
    segments = group_words(args.session_id, words, diar["exclusive_diarization"])

    args.out.parent.mkdir(parents=True, exist_ok=True)
    seglst = args.out.with_name(args.out.name + ".seglst.json")
    seglst.write_text(json.dumps(segments, ensure_ascii=False, indent=1) + "\n")
    write_rttm(args.session_id, diar["diarization"], args.out.with_name(args.out.name + ".rttm"))
    print(f"put  {seglst} ({len(segments)} 発話)")


if __name__ == "__main__":
    main()
