# /// script
# requires-python = ">=3.12"
# dependencies = [
#     "jiwer==4.0.0",
#     "rapidfuzz==3.14.7",
#     "meeteval==0.4.3",
#     "kaldialign==0.12.0",
#     "simplejson==4.3.0",
# ]
# ///
"""既存ツールの出力を、突き合わせ test の期待値 JSON にする。

使い方: uv run tools/gen_parity.py {jiwer,meeteval-cpwer}
"""

import argparse
import json
from importlib.metadata import version
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_PARITY_DIR = REPO_ROOT / "tests" / "parity"

JIWER_VERSION = "4.0.0"
MEETEVAL_VERSION = "0.4.3"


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

    check_version("jiwer", JIWER_VERSION)
    case_dir = parity_dir / "jiwer"
    cases = read_cases(case_dir)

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
    write_expected(case_dir, expected)


def gen_meeteval_cpwer(parity_dir: Path) -> None:
    """parity_dir/meeteval-cpwer/cases.json の各 case を MeetEval の cpWER で採点する。

    結果は expected.json に書く。

    case の ref と hyp は parity_dir からの相対 path の SegLST。正規化はしない。
    """
    import meeteval

    check_version("meeteval", MEETEVAL_VERSION)
    case_dir = parity_dir / "meeteval-cpwer"
    cases = read_cases(case_dir)

    results = []
    for case in cases:
        scores = meeteval.wer.cpwer(parity_dir / case["ref"], parity_dir / case["hyp"])
        sessions = []
        for session_id, score in sorted(scores.items()):
            sessions.append(
                {
                    "session_id": session_id,
                    "n": score.length,
                    "errors": score.errors,
                    "substitutions": score.substitutions,
                    "deletions": score.deletions,
                    "insertions": score.insertions,
                    # ref か hyp の片方が None の組は、対応する相手がいない話者
                    "assignment": sorted(
                        [r, h] for r, h in score.assignment if r is not None and h is not None
                    ),
                    "unmatched_ref": sorted(r for r, h in score.assignment if h is None),
                    "unmatched_hyp": sorted(h for r, h in score.assignment if r is None),
                }
            )
        results.append({"id": case["id"], "sessions": sessions})

    expected = {"tool": "meeteval", "version": MEETEVAL_VERSION, "cases": results}
    write_expected(case_dir, expected)


def check_version(package: str, required: str) -> None:
    """入っている package の版が required でなければ止める。"""
    actual = version(package)
    if actual != required:
        raise SystemExit(f"{package} {required} が必要です。入っているのは {actual} です")


def read_cases(case_dir: Path) -> list[dict]:
    """case_dir/cases.json を読み、id の重複を確かめる。"""
    cases = json.loads((case_dir / "cases.json").read_text(encoding="utf-8"))
    ids = [case["id"] for case in cases]
    if len(ids) != len(set(ids)):
        raise SystemExit(f"{case_dir / 'cases.json'} の id が重複しています")
    return cases


def write_expected(case_dir: Path, expected: dict) -> None:
    """期待値を case_dir/expected.json に書く。"""
    text = json.dumps(expected, ensure_ascii=False, indent=2) + "\n"
    (case_dir / "expected.json").write_text(text, encoding="utf-8")


GENERATORS = {"jiwer": gen_jiwer, "meeteval-cpwer": gen_meeteval_cpwer}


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
