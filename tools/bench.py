# /// script
# requires-python = ">=3.12"
# dependencies = [
#     "meeteval==0.4.3",
#     "simplejson==4.3.0",
#     "pyannote.metrics==4.3.0",
#     "pyannote.core==6.1.0",
#     "scipy==1.18.1",
#     "tmolus",
# ]
# [tool.uv.sources]
# tmolus = { path = ".." }
# ///
"""tmolus と既存ツールの cpWER・tcpWER・DER の実行時間を、同じ入力で測る。

使い方: uv run tools/bench.py [--repeat N] [--scales 1,4,16]
入力は AMI ES2004a の参照と VibeVoice の仮説。scale 倍の長さの 1 session を、
時刻をずらして並べて作る。結果は README に貼れる markdown の表で出す。
cpWER・tcpWER は MeetEval、DER は pyannote.metrics と比べる。
"""

import argparse
import json
import os
import platform
import statistics
import subprocess
import sys
import tempfile
import time
from decimal import Decimal
from importlib.metadata import version
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[1]
AMI_DIR = REPO_ROOT / "tests" / "parity" / "ami" / "ES2004a"
TMOLUS_BIN = REPO_ROOT / "target" / "release" / "tmolus"

MEETEVAL_VERSION = "0.4.3"
PYANNOTE_METRICS_VERSION = "4.3.0"
TCP_COLLAR = 5.0
# DER の collar の全幅。境界の前後 0.25 秒ずつを外す
DER_COLLAR_WIDTH = 0.5
# 並べた会議の間に空ける秒数。前の会議の発話と時刻が重ならないようにする
GAP_SECONDS = 60.0


def tile(segments: list[dict], scale: int, span: float) -> list[dict]:
    """segments を scale 回、span 秒ずつ時刻をずらして 1 つの session に並べる。"""
    tiled = []
    for k in range(scale):
        offset = k * span
        for s in segments:
            start = round(s["start_time"] + offset, 2)
            end = round(s["end_time"] + offset, 2)
            tiled.append({**s, "start_time": start, "end_time": end})
    return tiled


def write_inputs(dest: Path, scale: int) -> tuple[Path, Path, int]:
    """scale 倍の ref と hyp を dest に書き、path と ref の単語数を返す。"""
    names = ("ref.seglst.json", "vibevoice.seglst.json")
    inputs = [json.loads((AMI_DIR / name).read_text(encoding="utf-8")) for name in names]
    # ref と hyp を同じ幅でずらし、複製どうしで両者の時刻の関係を保つ
    span = max(s["end_time"] for segments in inputs for s in segments) + GAP_SECONDS
    paths = []
    for name, segments in zip(names, inputs, strict=True):
        path = dest / f"x{scale}.{name}"
        path.write_text(json.dumps(tile(segments, scale, span)), encoding="utf-8")
        paths.append(path)
    words = sum(len(s["words"].split()) for s in inputs[0]) * scale
    return paths[0], paths[1], words


def median_seconds(repeat: int, run, *args):
    """run(*args) を 1 回空回ししてから repeat 回呼び、秒の中央値と最後の戻り値を返す。"""
    result = run(*args)
    times = []
    for _ in range(repeat):
        start = time.perf_counter()
        result = run(*args)
        times.append(time.perf_counter() - start)
    return statistics.median(times), result


def meeteval_api(metric: str, ref: Path, hyp: Path):
    """MeetEval の Python API で採点し、(誤り数, ref の単語数) を返す。"""
    import meeteval

    if metric == "cpwer":
        scores = meeteval.wer.cpwer(ref, hyp)
    else:
        # MeetEval は file の時刻を Decimal で読むので、collar も Decimal で渡す
        scores = meeteval.wer.tcpwer(ref, hyp, collar=Decimal(str(TCP_COLLAR)))
    total = sum(scores.values())
    return total.errors, total.length


def tmolus_api(metric: str, ref: Path, hyp: Path):
    """tmolus の Python API で採点し、(誤り数, ref の単語数) を返す。"""
    import tmolus

    collar = TCP_COLLAR if metric == "tcpwer" else None
    score = tmolus.evaluate(ref, hyp, metrics=[metric], collar=collar)[metric]
    return score.errors, score.n


def meeteval_cli(metric: str, ref: Path, hyp: Path, out: Path):
    """MeetEval の CLI で採点し、書かせた結果の file から (誤り数, ref の単語数) を返す。"""
    avg = out / "avg.json"
    cmd = [str(Path(sys.executable).parent / "meeteval-wer"), metric, "-r", str(ref)]
    cmd += ["-h", str(hyp), "--average-out", str(avg)]
    cmd += ["--per-reco-out", str(out / "per_reco.json")]
    if metric == "tcpwer":
        # MeetEval 0.4.3 の CLI は小数の collar で TypeError になるので、整数の表記で渡す
        cmd += ["--collar", f"{TCP_COLLAR:g}"]
    subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    result = json.loads(avg.read_text(encoding="utf-8"))
    return result["errors"], result["length"]


def tmolus_cli(metric: str, ref: Path, hyp: Path):
    """tmolus の CLI で採点し、JSON の出力から (誤り数, ref の単語数) を返す。"""
    cmd = [str(TMOLUS_BIN), "score", str(ref), str(hyp), "--metrics", metric, "--format", "json"]
    if metric == "tcpwer":
        cmd += ["--collar", str(TCP_COLLAR)]
    out = subprocess.run(cmd, check=True, capture_output=True, text=True).stdout
    (score,) = json.loads(out)["metrics"]
    return score["errors"], score["n"]


def write_der_inputs(dest: Path, scale: int) -> tuple[Path, Path, Path, int]:
    """scale 倍の ref・hyp の RTTM と UEM を dest に書き、path と ref の発話数を返す。"""
    names = ("ref.rttm", "vibevoice.rttm")
    rows = [read_rttm(AMI_DIR / name) for name in names]
    (uem_line,) = (AMI_DIR / "ref.uem").read_text(encoding="utf-8").split("\n", 1)[:1]
    uem_fields = uem_line.split()
    uem_begin, uem_end = float(uem_fields[2]), float(uem_fields[3])
    ends = [start + dur for utterances in rows for _, _, start, dur in utterances]
    # ref と hyp と UEM を同じ幅でずらし、複製どうしで時刻の関係を保つ
    span = max([*ends, uem_end]) + GAP_SECONDS
    paths = []
    for name, utterances in zip(names, rows, strict=True):
        lines = []
        for k in range(scale):
            for session, speaker, start, dur in utterances:
                begin = start + k * span
                lines.append(
                    f"SPEAKER {session} 1 {begin:.3f} {dur:.3f} <NA> <NA> {speaker} <NA> <NA>"
                )
        path = dest / f"x{scale}.{name}"
        path.write_text("\n".join(lines) + "\n", encoding="utf-8")
        paths.append(path)
    uem_path = dest / f"x{scale}.ref.uem"
    uem_lines = [
        f"{uem_fields[0]} {uem_fields[1]} {uem_begin + k * span:.6f} {uem_end + k * span:.6f}"
        for k in range(scale)
    ]
    uem_path.write_text("\n".join(uem_lines) + "\n", encoding="utf-8")
    return paths[0], paths[1], uem_path, len(rows[0]) * scale


def read_rttm(path: Path) -> list[tuple[str, str, float, float]]:
    """RTTM の SPEAKER 行を (session, 話者, 始まり, 長さ) の list にする。"""
    utterances = []
    for line in path.read_text(encoding="utf-8").splitlines():
        fields = line.split()
        if fields and fields[0] == "SPEAKER":
            utterances.append((fields[1], fields[7], float(fields[3]), float(fields[4])))
    return utterances


def pyannote_der(ref: Path, hyp: Path, uem: Path) -> float:
    """pyannote.metrics で、file を読むところから DER を求める。

    同じ話者の発話どうしの重なりを残すため、発話ごとに別の track にする。
    """
    from pyannote.core import Annotation, Segment, Timeline
    from pyannote.metrics.diarization import DiarizationErrorRate

    def annotation(path: Path) -> Annotation:
        ann = Annotation()
        for track, (_, speaker, start, dur) in enumerate(read_rttm(path)):
            ann[Segment(start, start + dur), track] = speaker
        return ann

    spans = [line.split()[2:4] for line in uem.read_text(encoding="utf-8").splitlines()]
    timeline = Timeline([Segment(float(b), float(e)) for b, e in spans])
    metric = DiarizationErrorRate(collar=DER_COLLAR_WIDTH)
    return metric(annotation(ref), annotation(hyp), uem=timeline)


def tmolus_der_api(ref: Path, hyp: Path, uem: Path) -> float:
    """tmolus の Python API で DER を求める。"""
    import tmolus

    result = tmolus.evaluate(
        ref, hyp, metrics=["der"], der_collar_width=DER_COLLAR_WIDTH, uem=str(uem)
    )
    return result["der"].rate


def tmolus_der_cli(ref: Path, hyp: Path, uem: Path) -> float:
    """tmolus の CLI で DER を求める。"""
    cmd = [str(TMOLUS_BIN), "score", str(ref), str(hyp), "--metrics", "der"]
    cmd += ["--der-collar-width", str(DER_COLLAR_WIDTH), "--uem", str(uem), "--format", "json"]
    out = subprocess.run(cmd, check=True, capture_output=True, text=True).stdout
    (score,) = json.loads(out)["metrics"]
    return score["rate"]


def machine() -> str:
    """測った machine を 1 行で返す。"""
    cpu = platform.processor() or platform.machine()
    cpuinfo = Path("/proc/cpuinfo")
    if cpuinfo.exists():
        for line in cpuinfo.read_text().splitlines():
            if line.startswith("model name"):
                cpu = line.split(":", 1)[1].strip()
                break
    system = f"{platform.system()}、Python {platform.python_version()}"
    return f"{cpu}、{os.cpu_count()} 論理 core、{system}"


def fmt(seconds: float) -> str:
    """秒を読みやすい単位の文字列にする。"""
    if seconds < 1:
        return f"{seconds * 1000:.1f} ms"
    return f"{seconds:.2f} s"


def measure_der(tmp: Path, scale: int, repeat: int) -> str:
    """scale 倍の入力で DER の時間を測り、表の 1 行を返す。値が食い違ったら止める。"""
    ref, hyp, uem, utterances = write_der_inputs(tmp, scale)
    p_api, p_rate = median_seconds(repeat, pyannote_der, ref, hyp, uem)
    t_api, t_rate = median_seconds(repeat, tmolus_der_api, ref, hyp, uem)
    t_cli, t_cli_rate = median_seconds(repeat, tmolus_der_cli, ref, hyp, uem)
    # 速さだけでなく、3 通りが同じ数字を出していることも確かめる
    if not (abs(p_rate - t_rate) < 1e-9 and t_rate == t_cli_rate):
        raise SystemExit(
            f"x{scale} DER: pyannote.metrics {p_rate}、tmolus API {t_rate}、tmolus CLI {t_cli_rate}"
        )
    label = f"ES2004a x{scale} ({utterances:,} 発話)"
    cells = [label, fmt(p_api), fmt(t_api), fmt(t_cli)]
    return "| " + " | ".join(cells) + " |"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repeat", type=int, default=5, help="1 つの条件を測る回数")
    parser.add_argument("--scales", default="1,4,16", help="会議を何回並べるか (, 区切り)")
    args = parser.parse_args()

    if version("meeteval") != MEETEVAL_VERSION:
        raise SystemExit(f"meeteval {MEETEVAL_VERSION} が必要です")
    if version("pyannote.metrics") != PYANNOTE_METRICS_VERSION:
        raise SystemExit(f"pyannote.metrics {PYANNOTE_METRICS_VERSION} が必要です")
    subprocess.run(
        ["cargo", "build", "--release", "--quiet", "-p", "tmolus-cli"], cwd=REPO_ROOT, check=True
    )

    header = "| 入力 | 指標 | MeetEval API | tmolus API | MeetEval CLI | tmolus CLI |"
    rows = [header, "| --- | --- | --: | --: | --: | --: |"]
    der_header = "| 入力 | pyannote.metrics API | tmolus API | tmolus CLI |"
    der_rows = [der_header, "| --- | --: | --: | --: |"]
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        for scale in (int(s) for s in args.scales.split(",")):
            ref, hyp, words = write_inputs(tmp, scale)
            for metric, name in (("cpwer", "cpWER"), ("tcpwer", "tcpWER")):
                m_api, m_counts = median_seconds(args.repeat, meeteval_api, metric, ref, hyp)
                t_api, t_counts = median_seconds(args.repeat, tmolus_api, metric, ref, hyp)
                m_cli, m_cli_counts = median_seconds(
                    args.repeat, meeteval_cli, metric, ref, hyp, tmp
                )
                t_cli, t_cli_counts = median_seconds(args.repeat, tmolus_cli, metric, ref, hyp)
                # 速さだけでなく、API と CLI の 4 通りが同じ数字を出していることも確かめる
                counts = {m_counts, t_counts, m_cli_counts, t_cli_counts}
                if len(counts) != 1:
                    raise SystemExit(
                        f"x{scale} {name}: MeetEval API {m_counts}、tmolus API {t_counts}、"
                        f"MeetEval CLI {m_cli_counts}、tmolus CLI {t_cli_counts}"
                    )
                label = f"ES2004a x{scale} ({words:,} 語)"
                cells = [label, name, fmt(m_api), fmt(t_api), fmt(m_cli), fmt(t_cli)]
                rows.append("| " + " | ".join(cells) + " |")
                print(rows[-1], file=sys.stderr)
            der_rows.append(measure_der(tmp, scale, args.repeat))
            print(der_rows[-1], file=sys.stderr)

    commit = subprocess.run(
        ["git", "rev-parse", "--short", "HEAD"], cwd=REPO_ROOT, capture_output=True, text=True
    ).stdout.strip()
    print(f"- machine: {machine()}")
    print(
        f"- 版: tmolus {version('tmolus')} (commit {commit})、MeetEval {MEETEVAL_VERSION}、"
        f"pyannote.metrics {PYANNOTE_METRICS_VERSION}"
    )
    print(f"- 回数: 1 回空回ししてから {args.repeat} 回測った中央値")
    print(f"- tcpWER の collar: {TCP_COLLAR:g} 秒、DER の collar: 全幅 {DER_COLLAR_WIDTH:g} 秒")
    print()
    print("\n".join(rows))
    print()
    print("\n".join(der_rows))


if __name__ == "__main__":
    main()
