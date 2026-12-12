# /// script
# requires-python = ">=3.12"
# dependencies = [
#     "transformers==5.27.1",
#     "accelerate==1.16.0",
#     "bitsandbytes==0.51.0",
#     "torch==2.15.0",
#     "librosa==1.0.1",
# ]
# ///
"""VibeVoice-ASR で話者つきの書き起こしを推論し、仮説を SegLST と RTTM で書き出す。

1 回の推論で話者・開始・終了・文字列が出る。1 本の音声は 60 分までを 1 パスで扱う。
重みは BF16 で約 16 GB あり、VRAM 16 GB には載らないので、既定で 4 bit に量子化して読む。

使い方:
    uv run tools/infer_vibevoice.py data/ami/ES2004a/ES2004a.Mix-Headset.wav \\
        --session-id ES2004a --out data/ami/ES2004a/vibevoice
"""

import argparse
import json
from pathlib import Path

MODEL = "microsoft/VibeVoice-ASR-HF"


def load(quant: str):
    """processor と model を読む。quant は 4bit、8bit、none のどれか。"""
    import torch
    from transformers import (
        AutoProcessor,
        BitsAndBytesConfig,
        VibeVoiceAsrForConditionalGeneration,
    )

    quantization = {
        "4bit": BitsAndBytesConfig(
            load_in_4bit=True,
            bnb_4bit_quant_type="nf4",
            bnb_4bit_compute_dtype=torch.bfloat16,
        ),
        "8bit": BitsAndBytesConfig(load_in_8bit=True),
        "none": None,
    }[quant]
    processor = AutoProcessor.from_pretrained(MODEL)
    model = VibeVoiceAsrForConditionalGeneration.from_pretrained(
        MODEL,
        device_map="auto",
        dtype=torch.bfloat16,
        quantization_config=quantization,
    )
    return processor, model


def transcribe(audio: Path, quant: str, chunk: int | None, max_new_tokens: int) -> list[dict]:
    """音声を推論し、Start・End・Speaker・Content を持つ dict の list を返す。"""
    import torch

    processor, model = load(quant)
    inputs = processor.apply_transcription_request(audio=str(audio)).to(
        model.device, torch.bfloat16
    )
    kwargs = {"max_new_tokens": max_new_tokens}
    if chunk is not None:
        # 音声 tokenizer を小さく区切って VRAM を節約する。3200 の倍数にする
        kwargs["acoustic_tokenizer_chunk_size"] = chunk
    with torch.inference_mode():
        output_ids = model.generate(**inputs, **kwargs)
    generated = output_ids[:, inputs["input_ids"].shape[1] :]
    parsed = processor.decode(generated, return_format="parsed")[0]
    if isinstance(parsed, str):
        raise SystemExit(f"出力を JSON として読めませんでした:\n{parsed[:2000]}")
    return parsed


def is_speech(u: dict) -> bool:
    """発話の要素なら True を返す。"""
    # VibeVoice は無音や環境音の区間を Speaker なしで出すので、それを除く
    keys = ("Speaker", "Start", "End")
    return all(u.get(k) is not None for k in keys) and bool((u.get("Content") or "").strip())


def to_seglst(session_id: str, utterances: list[dict]) -> list[dict]:
    """VibeVoice の出力のうち発話を SegLST の segment にする。話者番号は spk0 の形にする。"""
    return [
        {
            "session_id": session_id,
            "speaker": f"spk{u['Speaker']}",
            "start_time": round(float(u["Start"]), 3),
            "end_time": round(float(u["End"]), 3),
            "words": u["Content"].strip(),
        }
        for u in utterances
        if is_speech(u)
    ]


def write_rttm(segments: list[dict], dest: Path) -> None:
    """SegLST の segment を、話者分離の仮説として RTTM で書く。"""
    lines = [
        f"SPEAKER {s['session_id']} 1 {s['start_time']:.3f} "
        f"{s['end_time'] - s['start_time']:.3f} <NA> <NA> {s['speaker']} <NA> <NA>"
        for s in segments
    ]
    dest.write_text("\n".join(lines) + "\n")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("audio", type=Path)
    parser.add_argument("--session-id", required=True)
    parser.add_argument("--out", type=Path, required=True, help="出力ファイルの接頭辞")
    parser.add_argument("--quant", choices=["4bit", "8bit", "none"], default="4bit")
    parser.add_argument(
        "--chunk", type=int, default=None, help="VRAM が足りないときに 64000 などを渡す"
    )
    parser.add_argument("--max-new-tokens", type=int, default=32768)
    args = parser.parse_args()

    utterances = transcribe(args.audio, args.quant, args.chunk, args.max_new_tokens)
    segments = to_seglst(args.session_id, utterances)

    args.out.parent.mkdir(parents=True, exist_ok=True)
    # 発話以外の要素も確かめられるよう、モデルの出力をそのまま残す
    raw = args.out.with_name(args.out.name + ".raw.json")
    raw.write_text(json.dumps(utterances, ensure_ascii=False, indent=1) + "\n")
    skipped = [u for u in utterances if not is_speech(u)]
    if skipped:
        print(f"skip {len(skipped)} 個の発話以外の要素。例: {skipped[0]}")
    seglst = args.out.with_name(args.out.name + ".seglst.json")
    seglst.write_text(json.dumps(segments, ensure_ascii=False, indent=1) + "\n")
    write_rttm(segments, args.out.with_name(args.out.name + ".rttm"))
    print(f"put  {seglst} ({len(segments)} 発話)")


if __name__ == "__main__":
    main()
