# /// script
# requires-python = ">=3.12"
# dependencies = ["playwright==1.63.0"]
# ///
"""README とサイトに載せる `tmolus report` の例を作る。

使い方:
    cargo build --release -p tmolus-cli
    uv run tools/report_samples.py html --out _site/reports \
        --audio data/ami/ES2004a/ES2004a.Mix-Headset.wav
    uv run tools/report_samples.py screenshots --site _site/reports

- html: AMI ES2004a の VibeVoice-ASR の仮説と examples/ の report を英語と日本語で out に書く。
  --audio を渡すと、その WAV を out に写し、AMI の report から再生できるようにする
- screenshots: html の出力を開き、README に貼る PNG を docs/assets/report/ に書く。
  Chromium が無ければ `uv run --with playwright==1.63.0 playwright install chromium` で入れる
"""

import argparse
import html
import json
import shutil
import subprocess
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[1]
AMI_DIR = REPO_ROOT / "tests" / "parity" / "ami" / "ES2004a"
EXAMPLES_DIR = REPO_ROOT / "examples"
ASSETS_DIR = REPO_ROOT / "docs" / "assets" / "report"
AMI_AUDIO = "ES2004a.Mix-Headset.wav"
LANGUAGES = ("en", "ja")

INDEX_HTML = """<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>tmolus report samples</title>
<style>
body {{
  font-family: system-ui, sans-serif; max-width: 720px;
  margin: 40px auto; padding: 0 16px; line-height: 1.6;
}}
small {{ color: #555; }}
</style>
</head>
<body>
<h1>tmolus report samples</h1>
<p>HTML files written by <code>tmolus report</code>.
Each opens on its own and makes no network requests.</p>
<ul>
{items}
</ul>
<p><small>{audio_note}AMI Meeting Corpus, AMI Consortium, is licensed under
<a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>
(<a href="https://groups.inf.ed.ac.uk/ami/corpus/">groups.inf.ed.ac.uk/ami/corpus</a>).
The hypothesis is the output of VibeVoice-ASR on the Mix-Headset audio.</small></p>
</body>
</html>
"""


def run_report(tmolus: str, args: list[str], out: Path) -> None:
    """tmolus report を実行し、out に HTML を書く。警告は標準 error にそのまま出す。"""
    subprocess.run([tmolus, "report", *args, "-o", str(out)], check=True)
    print(f"put  {out}")


def ami_ref_with_audio(tmp: Path) -> Path:
    """AMI の参照に、HTML と同じ folder の WAV を指す audio_path を足した file を作る。"""
    segments = json.loads((AMI_DIR / "ref.seglst.json").read_text())
    for seg in segments:
        seg["audio_path"] = AMI_AUDIO
    path = tmp / "ref.seglst.json"
    path.write_text(json.dumps(segments, ensure_ascii=False))
    return path


def build_html(out: Path, tmolus: str, audio: Path | None) -> None:
    """AMI と examples の report、一覧の index.html を out に書く。"""
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        if audio is None:
            ami_ref = AMI_DIR / "ref.seglst.json"
        else:
            shutil.copyfile(audio, out / AMI_AUDIO)
            ami_ref = ami_ref_with_audio(Path(tmp))
        for lang in LANGUAGES:
            run_report(
                tmolus,
                [
                    str(ami_ref),
                    str(AMI_DIR / "vibevoice.seglst.json"),
                    "--metric",
                    "cpwer",
                    "--normalizer",
                    "lower,punct",
                    "--uem",
                    str(AMI_DIR / "ref.uem"),
                    "--title",
                    "AMI ES2004a: VibeVoice-ASR",
                    "--language",
                    lang,
                ],
                out / f"ami-es2004a-{lang}.html",
            )
            run_report(
                tmolus,
                [
                    str(EXAMPLES_DIR / "ref.seglst.json"),
                    str(EXAMPLES_DIR / "hyp.seglst.json"),
                    "--metric",
                    "cpcer",
                    "--title",
                    "examples/",
                    "--language",
                    lang,
                ],
                out / f"examples-{lang}.html",
            )
    items = "\n".join(
        f'<li><a href="{name}-{lang}.html">{html.escape(label)} ({lang})</a></li>'
        for name, label in (
            ("ami-es2004a", "AMI ES2004a, cpWER, English meeting"),
            ("examples", "examples/, cpCER, Japanese sample"),
        )
        for lang in LANGUAGES
    )
    audio_note = "" if audio is None else "Press ▶ in the AMI report to play the meeting audio. "
    (out / "index.html").write_text(INDEX_HTML.format(items=items, audio_note=audio_note))
    print(f"put  {out / 'index.html'}")


def take_screenshots(site: Path, out: Path, chromium: str | None) -> None:
    """AMI の report の上端と timeline を、言語ごとに PNG で out に書く。"""
    from playwright.sync_api import sync_playwright

    out.mkdir(parents=True, exist_ok=True)
    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=chromium)
        # GitHub の README は幅 1012px 前後で表示されるので、2 倍の解像度で撮る
        page = browser.new_page(viewport={"width": 1280, "height": 800}, device_scale_factor=2)
        for lang in LANGUAGES:
            page.goto((site / f"ami-es2004a-{lang}.html").resolve().as_uri())
            page.wait_for_load_state("load")
            summary = out / f"summary-{lang}.png"
            # 下端に固定の再生 bar は、音声の有無で文言が変わるので写さない
            page.screenshot(path=summary, clip={"x": 0, "y": 0, "width": 1280, "height": 740})
            print(f"put  {summary}")
            box = page.locator("#timeline-section").bounding_box()
            if box is None:
                raise SystemExit(f"ami-es2004a-{lang}.html に timeline がありません")
            timeline = out / f"timeline-{lang}.png"
            page.screenshot(
                path=timeline,
                full_page=True,
                clip={"x": 0, "y": box["y"] - 16, "width": 1280, "height": 760},
            )
            print(f"put  {timeline}")
        browser.close()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    p_html = sub.add_parser("html", help="report の HTML と index.html を書く")
    p_html.add_argument("--out", type=Path, required=True)
    p_html.add_argument("--tmolus", default=str(REPO_ROOT / "target" / "release" / "tmolus"))
    p_html.add_argument("--audio", type=Path, help=f"AMI の {AMI_AUDIO}")
    p_shot = sub.add_parser("screenshots", help="README に貼る PNG を書く")
    p_shot.add_argument("--site", type=Path, required=True, help="html の --out に渡した folder")
    p_shot.add_argument("--out", type=Path, default=ASSETS_DIR)
    p_shot.add_argument("--chromium", help="Chromium の実行 file。省略で playwright の既定")
    args = parser.parse_args()
    if args.command == "html":
        build_html(args.out, args.tmolus, args.audio)
    else:
        take_screenshots(args.site, args.out, args.chromium)


if __name__ == "__main__":
    main()
