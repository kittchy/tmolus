# /// script
# requires-python = ">=3.12"
# dependencies = ["lhotse==2.0.1", "huggingface-hub==2.7.0"]
# ///
"""評価用の公開データを取得し、参照を SegLST と RTTM で書き出す。

使い方:
    uv run tools/fetch_data.py meeteval
    uv run tools/fetch_data.py ami --meetings ES2004a IS1009a
    HF_TOKEN=... uv run tools/fetch_data.py voxconverse

- meeteval: MeetEval v0.4.3 の example_files を tests/parity/meeteval/ に取り直す
- ami: AMI の Mix-Headset 音声と参照を data/ami/ に置く。音声は commit しない
- voxconverse: VoxConverse test の参照と pyannote 3.1 の公開仮説の RTTM を
  tests/parity/voxconverse/ に取り直す。音声は取らない
"""

import argparse
import hashlib
import json
import os
import shutil
import urllib.request
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_PARITY_DIR = REPO_ROOT / "tests" / "parity"
DEFAULT_DATA_DIR = REPO_ROOT / "data"

MEETEVAL_REF = "v0.4.3"
MEETEVAL_FILES = [
    "hyp.rttm",
    "hyp.seglst.json",
    "hyp.stm",
    "hyp1.ctm",
    "hyp2.ctm",
    "hypA.stm",
    "hypB.stm",
    "hyp_siso.stm",
    "ref.rttm",
    "ref.seglst.json",
    "ref.stm",
    "refA.stm",
    "refB.stm",
    "ref_siso.stm",
    "text_hyp",
    "text_ref",
    "uem.uem",
]

AMI_URL = "https://groups.inf.ed.ac.uk/ami"
AMI_ANNOTATIONS = "ami_public_manual_1.6.2.zip"
# 話者分離の参照は pyannote/AMI-diarization-setup の only_words を使う。commit を固定する
AMI_SETUP_URL = (
    "https://raw.githubusercontent.com/pyannote/AMI-diarization-setup/"
    "67c2d539286e89f68952d5dcf83912bd9f01dfae"
)

# VoxConverse の参照。v0.3 の修正が入った master の commit を固定する
VOXCONVERSE_URL = (
    "https://raw.githubusercontent.com/joonson/voxconverse/24bf60be297701cd7e4ef18550c6d390c1b87365"
)
# pyannote/speaker-diarization-3.1 が公開している VoxConverse test の推論結果。
# gated なので token が要る
PYANNOTE31_REPO = "pyannote/speaker-diarization-3.1"
PYANNOTE31_VOXCONVERSE_FILE = (
    "reproducible_research/VoxConverse.SpeakerDiarization.Benchmark.test.rttm"
)
# 既定の session の仮説を切り出した結果の sha256。公開 file が差し替わったら気づけるようにする
PYANNOTE31_VOXCONVERSE_SHA256 = "14a682b77ce0a407ec12af987077b7d963df3c645cbbe1fe784b4dac92729609"
# 公開仮説の file の先頭にある、2〜20 分・話者 4〜13 人の 5 session
VOXCONVERSE_SESSIONS = ["aepyx", "aggyz", "aiqwk", "aorju", "auzru"]


def download(url: str, dest: Path) -> None:
    """url を dest に保存する。既にあれば何もしない。"""
    if dest.exists():
        print(f"skip {dest}")
        return
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_suffix(dest.suffix + ".part")
    print(f"get  {url}")
    with urllib.request.urlopen(url) as res, tmp.open("wb") as f:
        shutil.copyfileobj(res, f)
    tmp.rename(dest)


def fetch_meeteval(out: Path) -> None:
    """MeetEval の example_files と LICENSE を out に保存する。"""
    base = f"https://raw.githubusercontent.com/fgnt/meeteval/{MEETEVAL_REF}"
    for name in MEETEVAL_FILES:
        download(f"{base}/example_files/{name}", out / name)
    download(f"{base}/LICENSE", out / "LICENSE")


def ami_split(meeting: str) -> str:
    """meeting が AMI-diarization-setup のどの split にあるかを返す。"""
    for split in ("train", "dev", "test"):
        path = f"{AMI_SETUP_URL}/lists/{split}.meetings.txt"
        with urllib.request.urlopen(path) as res:
            if meeting in res.read().decode().split():
                return split
    raise SystemExit(f"{meeting} は AMI-diarization-setup の list にありません")


def write_ami_seglst(meeting: str, annotations: dict, dest: Path) -> None:
    """lhotse が読んだ AMI の発話を、1 会議分の SegLST にして書く。"""
    segments = [
        {
            "session_id": meeting,
            "speaker": seg.speaker,
            "start_time": round(seg.start_time, 3),
            "end_time": round(seg.end_time, 3),
            "words": seg.text,
        }
        for (meet_id, _, _), segs in annotations.items()
        if meet_id == meeting
        for seg in segs
        if seg.text
    ]
    segments.sort(key=lambda s: (s["start_time"], s["speaker"]))
    dest.write_text(json.dumps(segments, ensure_ascii=False, indent=1) + "\n")
    print(f"put  {dest} ({len(segments)} 発話)")


def fetch_ami(out: Path, meetings: list[str]) -> None:
    """AMI の音声、SegLST の参照、RTTM と UEM の参照を out に保存する。"""
    from lhotse.recipes.ami import parse_ami_annotations

    zip_path = out / "annotations" / AMI_ANNOTATIONS
    download(f"{AMI_URL}/AMICorpusAnnotations/{AMI_ANNOTATIONS}", zip_path)
    # 句読点と大文字小文字は残す。正規化は tmolus の側で選ぶ
    annotations = parse_ami_annotations(zip_path, normalize="none", keep_punctuation=True)

    for meeting in meetings:
        mdir = out / meeting
        wav = f"{meeting}.Mix-Headset.wav"
        download(f"{AMI_URL}/AMICorpusMirror/amicorpus/{meeting}/audio/{wav}", mdir / wav)
        write_ami_seglst(meeting, annotations, mdir / "ref.seglst.json")
        split = ami_split(meeting)
        download(f"{AMI_SETUP_URL}/only_words/rttms/{split}/{meeting}.rttm", mdir / "ref.rttm")
        download(f"{AMI_SETUP_URL}/uems/{split}/{meeting}.uem", mdir / "ref.uem")


def fetch_voxconverse(out: Path, sessions: list[str], token: str) -> None:
    """VoxConverse test の参照と pyannote 3.1 の仮説から sessions を切り出し、out に書く。"""
    ref = []
    for session in sessions:
        with urllib.request.urlopen(f"{VOXCONVERSE_URL}/test/{session}.rttm") as res:
            # file の末尾に改行が無くても、次の session の行とつながらないようにする
            ref.append(res.read().decode().rstrip("\n") + "\n")
    write_text(out / "ref.rttm", "".join(ref))

    from huggingface_hub import hf_hub_download

    # token は Hugging Face の host にだけ送る。urllib はリダイレクト先にも Authorization を送る
    path = hf_hub_download(PYANNOTE31_REPO, PYANNOTE31_VOXCONVERSE_FILE, token=token)
    lines = Path(path).read_text(encoding="utf-8").splitlines(keepends=True)
    # 公開 file の行の順を保ったまま、session を切り出す
    hyp = "".join(line for line in lines if line.split()[1:2] and line.split()[1] in sessions)
    if sessions == VOXCONVERSE_SESSIONS:
        digest = hashlib.sha256(hyp.encode()).hexdigest()
        if digest != PYANNOTE31_VOXCONVERSE_SHA256:
            raise SystemExit(f"pyannote 3.1 の仮説の sha256 が違います: {digest}")
    write_text(out / "pyannote31.rttm", hyp)


def write_text(dest: Path, text: str) -> None:
    """text を dest に書く。"""
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_text(text, encoding="utf-8")
    print(f"put  {dest}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="dataset", required=True)

    me = sub.add_parser("meeteval", help="MeetEval の example_files")
    me.add_argument(
        "--parity-dir",
        type=Path,
        default=DEFAULT_PARITY_DIR,
        help="突き合わせ data の directory。この下の meeteval/ に置く",
    )

    ami = sub.add_parser("ami", help="AMI の Mix-Headset 音声と参照")
    ami.add_argument(
        "--data-dir",
        type=Path,
        default=DEFAULT_DATA_DIR,
        help="音声と中間ファイルの directory。この下の ami/ に置く",
    )
    # 既定は AMI-diarization-setup の test.mini.txt にある 1 会議
    ami.add_argument("--meetings", nargs="+", default=["ES2004a"])

    vc = sub.add_parser("voxconverse", help="VoxConverse test の参照と pyannote 3.1 の仮説")
    vc.add_argument(
        "--parity-dir",
        type=Path,
        default=DEFAULT_PARITY_DIR,
        help="突き合わせ data の directory。この下の voxconverse/ に置く",
    )
    vc.add_argument("--sessions", nargs="+", default=VOXCONVERSE_SESSIONS)

    args = parser.parse_args()
    if args.dataset == "meeteval":
        fetch_meeteval(args.parity_dir / "meeteval")
    elif args.dataset == "ami":
        fetch_ami(args.data_dir / "ami", args.meetings)
    else:
        token = os.environ.get("HF_TOKEN")
        if not token:
            raise SystemExit("HF_TOKEN が要ります。pyannote/speaker-diarization-3.1 は gated です")
        fetch_voxconverse(args.parity_dir / "voxconverse", args.sessions, token)


if __name__ == "__main__":
    main()
