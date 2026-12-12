# /// script
# requires-python = ">=3.12"
# dependencies = ["jiwer==4.0.0", "rapidfuzz==3.14.7"]
# ///
"""既存ツールの出力を、突き合わせ test の期待値 JSON にする。

使い方: uv run tools/gen_parity.py jiwer
"""

import argparse
import json
from importlib.metadata import version
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_PARITY_DIR = REPO_ROOT / "tests" / "parity"

JIWER_VERSION = "4.0.0"


def counts(output) -> dict[str, int]:
    """jiwer の結果から件数を取り出す。n は ref の token 数、errors は S + D + I。"""
    sub, dele, ins = output.substitutions, output.deletions, output.insertions
    return {
        "n": output.hits + sub + dele,
        "errors": sub + dele + ins,
        "substitutions": sub,
        "deletions": dele,
        "insertions": ins,
    }


def gen_jiwer(parity_dir: Path) -> None:
    """parity_dir/jiwer/cases.json の各 case を jiwer で採点し、expected.json に書く。

    WER は jiwer の既定の変換、CER も既定の変換を使う。
    CER は両端の空白を除き、間の空白は続いていてもまとめずに 1 つずつ 1 文字と数える。
    tmolus の cer_space="count" と比べるための値になる。
    """
    import jiwer

    actual = version("jiwer")
    if actual != JIWER_VERSION:
        raise SystemExit(f"jiwer {JIWER_VERSION} が必要です。入っているのは {actual} です")

    case_dir = parity_dir / "jiwer"
    cases = json.loads((case_dir / "cases.json").read_text(encoding="utf-8"))
    ids = [case["id"] for case in cases]
    if len(ids) != len(set(ids)):
        raise SystemExit("cases.json の id が重複しています")

    expected = {
        "tool": "jiwer",
        "version": JIWER_VERSION,
        "cases": [
            {
                "id": case["id"],
                "wer": counts(jiwer.process_words(case["ref"], case["hyp"])),
                "cer_space_count": counts(jiwer.process_characters(case["ref"], case["hyp"])),
            }
            for case in cases
        ],
    }
    text = json.dumps(expected, ensure_ascii=False, indent=2) + "\n"
    (case_dir / "expected.json").write_text(text, encoding="utf-8")


GENERATORS = {"jiwer": gen_jiwer}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("tool", choices=sorted(GENERATORS), help="期待値を作る相手のツール")
    parser.add_argument(
        "--parity-dir",
        type=Path,
        default=DEFAULT_PARITY_DIR,
        help=f"突き合わせ data の directory。既定は {DEFAULT_PARITY_DIR.relative_to(REPO_ROOT)}",
    )
    args = parser.parse_args()
    GENERATORS[args.tool](args.parity_dir)


if __name__ == "__main__":
    main()
