# /// script
# requires-python = ">=3.12"
# dependencies = [
#     "jiwer==4.0.0",
#     "rapidfuzz==3.14.7",
#     "meeteval==0.4.3",
#     "kaldialign==0.12.0",
#     "simplejson==4.3.0",
#     "pyannote.metrics==4.3.0",
#     "pyannote.core==6.1.0",
#     "scipy==1.18.1",
# ]
# ///
"""既存ツールの出力を、突き合わせ test の期待値 JSON にする。

使い方: uv run tools/gen_parity.py <tool>

<tool> は jiwer、meeteval-cpwer、meeteval-tcpwer、meeteval-orcwer、pyannote-der、
pyannote-jer、md-eval のどれか。
"""

import argparse
import decimal
import hashlib
import json
import re
import subprocess
import tempfile
import urllib.request
from collections import defaultdict
from importlib.metadata import version
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_PARITY_DIR = REPO_ROOT / "tests" / "parity"

JIWER_VERSION = "4.0.0"
MEETEVAL_VERSION = "0.4.3"
PYANNOTE_METRICS_VERSION = "4.3.0"
# 長さ 0 の区間を捨てる判定は pyannote.core、話者の対応は scipy が決めるので、これも固定する
PYANNOTE_CORE_VERSION = "6.1.0"
SCIPY_VERSION = "1.18.1"

# MeetEval 0.4.3 が取りに行くのと同じ file。中身は sha256 で固定する
MD_EVAL_URL = "https://raw.githubusercontent.com/nryant/dscore/master/scorelib/md-eval-22.pl"
MD_EVAL_SHA256 = "872aa955cbc3d57e6d4fd6fe2e699791739c1cb716cc89105bb4717415b9400d"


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
        results.append({"id": case["id"], "sessions": cp_sessions(scores)})

    expected = {"tool": "meeteval", "version": MEETEVAL_VERSION, "cases": results}
    write_expected(case_dir, expected)


def gen_meeteval_tcpwer(parity_dir: Path) -> None:
    """parity_dir/meeteval-tcpwer/cases.json の各 case を MeetEval の tcpWER で採点する。

    結果は expected.json に書く。

    case の ref と hyp は parity_dir からの相対 path の SegLST、collar は秒の文字列。
    SegLST の file を読むと時刻は Decimal になるので、collar も Decimal で渡す。
    float で渡すと、境界が接する token の組が丸め誤差で重なる扱いになることがある。
    単語時刻つきの SegLST は MeetEval 0.4.3 がそのまま扱えないので、1 単語 1 segment に展開する。
    そのとき ref・hyp とも pseudo word timing を使わず、単語の区間をそのまま使う。
    正規化はしない。
    """
    import meeteval
    from meeteval.io import SegLST

    check_version("meeteval", MEETEVAL_VERSION)
    case_dir = parity_dir / "meeteval-tcpwer"
    cases = read_cases(case_dir)

    results = []
    for case in cases:
        raw = [read_seglst(parity_dir / case[side]) for side in ("ref", "hyp")]
        word_timed = [has_word_timing(segments) for segments in raw]
        if word_timed[0] != word_timed[1]:
            raise SystemExit(f"{case['id']}: 単語時刻の有無は ref と hyp で揃えてください")
        options = {}
        if word_timed[0]:
            reference, hypothesis = (expand_words(segments) for segments in raw)
            options = {"ref_pseudo_word_timing": None, "hyp_pseudo_word_timing": None}
        else:
            reference, hypothesis = (SegLST.load(parity_dir / case[s]) for s in ("ref", "hyp"))
        scores = meeteval.wer.tcpwer(
            reference, hypothesis, collar=decimal.Decimal(case["collar"]), **options
        )
        results.append({"id": case["id"], "sessions": cp_sessions(scores)})

    expected = {"tool": "meeteval", "version": MEETEVAL_VERSION, "cases": results}
    write_expected(case_dir, expected)


def gen_meeteval_orcwer(parity_dir: Path) -> None:
    """parity_dir/meeteval-orcwer/cases.json の各 case を MeetEval の ORC-WER で採点する。

    結果は expected.json に書く。

    case の ref と hyp は parity_dir からの相対 path の SegLST。
    algorithm は厳密な `orcwer` か、近似の `greedy_orcwer`。正規化はしない。
    segment ごとの割り当ては ref の入力の順に並べ、単語の無い segment は None にする。
    MeetEval はそうした segment にも話者の名前の最初の stream を入れるが、割り当てに意味は無い。
    """
    import meeteval
    from meeteval.io import SegLST

    check_version("meeteval", MEETEVAL_VERSION)
    case_dir = parity_dir / "meeteval-orcwer"
    cases = read_cases(case_dir)
    functions = {"orcwer": meeteval.wer.orcwer, "greedy_orcwer": meeteval.wer.greedy_orcwer}

    results = []
    for case in cases:
        ref_path, hyp_path = (parity_dir / case[side] for side in ("ref", "hyp"))
        scores = functions[case["algorithm"]](SegLST.load(ref_path), SegLST.load(hyp_path))
        segments = defaultdict(list)
        for segment in read_seglst(ref_path):
            segments[segment["session_id"]].append(segment)
        sessions = []
        for session_id, score in sorted(scores.items()):
            assignment = [
                stream if segment["words"].split() else None
                for stream, segment in zip(score.assignment, segments[session_id], strict=True)
            ]
            sessions.append(
                {
                    "session_id": session_id,
                    "n": score.length,
                    "errors": score.errors,
                    "substitutions": score.substitutions,
                    "deletions": score.deletions,
                    "insertions": score.insertions,
                    "segment_assignment": assignment,
                }
            )
        results.append({"id": case["id"], "sessions": sessions})

    expected = {"tool": "meeteval", "version": MEETEVAL_VERSION, "cases": results}
    write_expected(case_dir, expected)


def read_seglst(path: Path) -> list[dict]:
    """SegLST の file を、小数を Decimal にして読む。

    MeetEval 0.4.3 の `SegLST.load` は list の時刻を Decimal にできずに落ちるので、自分で読む。
    """
    return json.loads(path.read_text(encoding="utf-8"), parse_float=decimal.Decimal)


def has_word_timing(segments: list[dict]) -> bool:
    """SegLST の segment が、list の words で単語ごとの時刻を持つか。"""
    return any(isinstance(segment["words"], list) for segment in segments)


def expand_words(segments: list[dict]):
    """単語時刻つきの SegLST を、1 単語 1 segment の MeetEval の SegLST にする。"""
    from meeteval.io import SegLST

    expanded = []
    for segment in segments:
        times = zip(segment["words"], segment["start_time"], segment["end_time"], strict=True)
        for word, start, end in times:
            expanded.append(
                {
                    **segment,
                    "words": word,
                    "start_time": decimal.Decimal(str(start)),
                    "end_time": decimal.Decimal(str(end)),
                }
            )
    return SegLST(expanded)


def cp_sessions(scores: dict) -> list[dict]:
    """MeetEval の cp 系の結果を、session ごとの件数と話者の対応にする。"""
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
    return sessions


def read_rttm(path: Path) -> dict[str, list[tuple[str, float, float]]]:
    """RTTM の SPEAKER 行を session ごとに、話者・始まり・終わりの組の list にする。"""
    sessions = defaultdict(list)
    for line in path.read_text(encoding="utf-8").splitlines():
        fields = line.split()
        if not fields or fields[0].upper() != "SPEAKER":
            continue
        start, duration = float(fields[3]), float(fields[4])
        sessions[fields[1]].append((fields[7], start, start + duration))
    return dict(sessions)


def read_uem(path: Path) -> dict[str, list[tuple[float, float]]]:
    """UEM を session ごとに、始まりと終わりの組の list にする。"""
    sessions = defaultdict(list)
    for line in path.read_text(encoding="utf-8").splitlines():
        fields = line.split()
        if fields:
            sessions[fields[0]].append((float(fields[2]), float(fields[3])))
    return dict(sessions)


def read_speaker_segments(path: Path) -> dict[str, list[tuple[str, float, float]]]:
    """RTTM か SegLST (.json) を、session ごとに話者・始まり・終わりの組の list にする。"""
    if path.suffix != ".json":
        return read_rttm(path)
    sessions = defaultdict(list)
    for seg in json.loads(path.read_text(encoding="utf-8")):
        sessions[seg["session_id"]].append((seg["speaker"], seg["start_time"], seg["end_time"]))
    return dict(sessions)


def pyannote_sessions(parity_dir: Path, metric_class, components) -> list[dict]:
    """parity_dir/der/cases.json の各 case を、pyannote.metrics の metric_class で
    session ごとに採点する。

    components は pyannote.metrics の detail を、期待値に書く dict にする関数。
    同じ話者の発話どうしの重なりを残すため、発話ごとに別の track にする。
    UEM が無い case は uem を渡さず、pyannote.metrics の既定の範囲で採点する。
    既定の範囲は、ref と hyp の発話がある範囲の全体。
    """
    from pyannote.core import Annotation, Segment, Timeline

    check_version("pyannote.metrics", PYANNOTE_METRICS_VERSION)
    check_version("pyannote.core", PYANNOTE_CORE_VERSION)
    check_version("scipy", SCIPY_VERSION)
    cases = read_cases(parity_dir / "der")

    def annotation(utterances: list[tuple[str, float, float]]) -> Annotation:
        ann = Annotation()
        for track, (speaker, start, end) in enumerate(utterances):
            ann[Segment(start, end), track] = speaker
        return ann

    results = []
    for case in cases:
        reference = read_speaker_segments(parity_dir / case["ref"])
        hypothesis = read_speaker_segments(parity_dir / case["hyp"])
        uem = read_uem(parity_dir / case["uem"]) if case["uem"] else {}
        metric = metric_class(
            collar=case["collar_width"], skip_overlap=case["overlap"] == "exclude"
        )
        sessions = []
        for session_id in sorted(reference):
            spans = uem.get(session_id)
            detail = metric(
                annotation(reference[session_id]),
                annotation(hypothesis.get(session_id, [])),
                uem=Timeline([Segment(b, e) for b, e in spans]) if spans else None,
                detailed=True,
            )
            sessions.append({"session_id": session_id, **components(detail)})
        results.append({"id": case["id"], "sessions": sessions})
    return results


def write_pyannote_expected(parity_dir: Path, results: list[dict], name: str) -> None:
    """pyannote.metrics の結果を parity_dir/der/name に書く。"""
    expected = {
        "tool": "pyannote.metrics",
        "version": PYANNOTE_METRICS_VERSION,
        "dependencies": {"pyannote.core": PYANNOTE_CORE_VERSION, "scipy": SCIPY_VERSION},
        "cases": results,
    }
    write_expected(parity_dir / "der", expected, name)


def gen_pyannote_der(parity_dir: Path) -> None:
    """parity_dir/der/cases.json の各 case を pyannote.metrics の DER で採点し、
    session ごとに expected.pyannote.json に書く。
    """
    from pyannote.metrics.diarization import DiarizationErrorRate

    def components(detail) -> dict:
        return {
            "miss": detail["missed detection"],
            "false_alarm": detail["false alarm"],
            "confusion": detail["confusion"],
            "total": detail["total"],
        }

    results = pyannote_sessions(parity_dir, DiarizationErrorRate, components)
    write_pyannote_expected(parity_dir, results, "expected.pyannote.json")


def gen_pyannote_jer(parity_dir: Path) -> None:
    """parity_dir/der/cases.json の各 case を pyannote.metrics の JER で採点し、
    session ごとに expected.pyannote-jer.json に書く。

    speaker_count は平均を取った ref の話者の数、speaker_error は話者ごとの誤り率の合計。
    """
    from pyannote.metrics.diarization import JaccardErrorRate

    def components(detail) -> dict:
        return {
            "speaker_count": detail["speaker count"],
            "speaker_error": detail["speaker error"],
        }

    results = pyannote_sessions(parity_dir, JaccardErrorRate, components)
    write_pyannote_expected(parity_dir, results, "expected.pyannote-jer.json")


def gen_md_eval(parity_dir: Path) -> None:
    """parity_dir/der/cases.json の md_eval が true の case を md-eval-22.pl で採点する。

    結果は session ごとに expected.md-eval.json に書く。
    md-eval の `-c` は collar の片側の秒数なので、case の全幅の半分を渡す。
    exclude は `-1` を付ける。
    md-eval は UEM が無いと ref の範囲だけを採点するので、UEM のある case だけを対象にする。
    session ごとに RTTM と UEM を切り出して 1 回ずつ実行する。
    """
    case_dir = parity_dir / "der"
    cases = [case for case in read_cases(case_dir) if case["md_eval"]]

    with tempfile.TemporaryDirectory() as tmp:
        tmp_dir = Path(tmp)
        script = fetch_md_eval(tmp_dir)
        results = []
        for case in cases:
            if not case["uem"]:
                raise SystemExit(f"{case['id']}: md_eval の case には uem が要ります")
            uem_lines = lines_by_session(parity_dir / case["uem"], 0)
            ref_lines = lines_by_session(parity_dir / case["ref"], 1)
            hyp_lines = lines_by_session(parity_dir / case["hyp"], 1)
            sessions = []
            for session_id in sorted(ref_lines):
                files = {}
                inputs = {"ref": ref_lines, "hyp": hyp_lines, "uem": uem_lines}
                for name, by_session in inputs.items():
                    files[name] = tmp_dir / f"{name}.txt"
                    text = "".join(by_session.get(session_id, []))
                    files[name].write_text(text, encoding="utf-8")
                command = ["perl", str(script), "-c", str(case["collar_width"] / 2)]
                command += ["-r", str(files["ref"]), "-s", str(files["hyp"])]
                # UEM が無いと md-eval は ref の範囲だけを採点し、tmolus と範囲が食い違う
                if not uem_lines.get(session_id):
                    raise SystemExit(f"{case['id']}: session {session_id} が UEM にありません")
                command += ["-u", str(files["uem"])]
                if case["overlap"] == "exclude":
                    command.append("-1")
                out = subprocess.run(command, capture_output=True, text=True, check=True).stdout
                sessions.append({"session_id": session_id, **parse_md_eval(out)})
            results.append({"id": case["id"], "sessions": sessions})

    expected = {"tool": "md-eval-22.pl", "sha256": MD_EVAL_SHA256, "cases": results}
    write_expected(case_dir, expected, "expected.md-eval.json")


def fetch_md_eval(dest: Path) -> Path:
    """md-eval-22.pl を dest に取り、sha256 が MD_EVAL_SHA256 と同じことを確かめる。"""
    with urllib.request.urlopen(MD_EVAL_URL) as response:
        body = response.read()
    digest = hashlib.sha256(body).hexdigest()
    if digest != MD_EVAL_SHA256:
        raise SystemExit(f"md-eval-22.pl の sha256 が違います: {digest}")
    path = dest / "md-eval-22.pl"
    path.write_bytes(body)
    return path


def lines_by_session(path: Path, column: int) -> dict[str, list[str]]:
    """file の行を、0 から数えて column 列目の session の id ごとに分ける。空行は捨てる。"""
    sessions = defaultdict(list)
    for line in path.read_text(encoding="utf-8").splitlines():
        fields = line.split()
        if fields:
            sessions[fields[column]].append(line + "\n")
    return dict(sessions)


def parse_md_eval(out: str) -> dict[str, float]:
    """md-eval の出力から全体の秒数を取り出す。"""

    def secs(label: str) -> float:
        (value,) = re.findall(rf"{label} =\s*([\d.]+) secs", out)
        return float(value)

    return {
        "miss": secs("MISSED SPEAKER TIME"),
        "false_alarm": secs("FALARM SPEAKER TIME"),
        "confusion": secs("SPEAKER ERROR TIME"),
        "total": secs("SCORED SPEAKER TIME"),
    }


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


def write_expected(case_dir: Path, expected: dict, name: str = "expected.json") -> None:
    """期待値を case_dir/name に書く。"""
    text = json.dumps(expected, ensure_ascii=False, indent=2) + "\n"
    (case_dir / name).write_text(text, encoding="utf-8")


GENERATORS = {
    "jiwer": gen_jiwer,
    "meeteval-cpwer": gen_meeteval_cpwer,
    "meeteval-tcpwer": gen_meeteval_tcpwer,
    "meeteval-orcwer": gen_meeteval_orcwer,
    "pyannote-der": gen_pyannote_der,
    "pyannote-jer": gen_pyannote_jer,
    "md-eval": gen_md_eval,
}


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
