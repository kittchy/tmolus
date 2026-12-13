# /// script
# requires-python = ">=3.12"
# dependencies = [
#     "meeteval==0.4.3",
#     "simplejson==4.3.0",
#     "tmolus",
# ]
# [tool.uv.sources]
# tmolus = { path = ".." }
# ///
"""tmolus と MeetEval の cpWER・tcpWER の実行時間を、同じ入力で測る。

使い方: uv run tools/bench.py [--repeat N] [--scales 1,4,16]
入力は AMI ES2004a の参照と VibeVoice の仮説。scale 倍の長さの 1 session を、
時刻をずらして並べて作る。結果は README に貼れる markdown の表で出す。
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
TCP_COLLAR = 5.0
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


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repeat", type=int, default=5, help="1 つの条件を測る回数")
    parser.add_argument("--scales", default="1,4,16", help="会議を何回並べるか (, 区切り)")
    args = parser.parse_args()

    if version("meeteval") != MEETEVAL_VERSION:
        raise SystemExit(f"meeteval {MEETEVAL_VERSION} が必要です")
    subprocess.run(
        ["cargo", "build", "--release", "--quiet", "-p", "tmolus-cli"], cwd=REPO_ROOT, check=True
    )

    header = "| 入力 | 指標 | MeetEval API | tmolus API | MeetEval CLI | tmolus CLI |"
    rows = [header, "| --- | --- | --: | --: | --: | --: |"]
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

    commit = subprocess.run(
        ["git", "rev-parse", "--short", "HEAD"], cwd=REPO_ROOT, capture_output=True, text=True
    ).stdout.strip()
    print(f"- machine: {machine()}")
    print(f"- 版: tmolus {version('tmolus')} (commit {commit})、MeetEval {MEETEVAL_VERSION}")
    print(f"- 回数: 1 回空回ししてから {args.repeat} 回測った中央値")
    print(f"- tcpWER の collar: {TCP_COLLAR:g} 秒")
    print()
    print("\n".join(rows))


if __name__ == "__main__":
    main()
