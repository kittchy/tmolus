---
name: report-samples
description: README.md・README.ja.md に貼っている `tmolus report` の screenshot を、今の report で撮り直す。「README の report の画像を更新して」「report の見た目を変えたので screenshot を撮り直して」と言われたときや、report の画面を変える PR を出すときに使う。
---

# README の report の例を撮り直す

README の「HTML report」「HTML レポート」の節には、AMI ES2004a（VibeVoice-ASR の仮説）の report の screenshot を貼っている。
HTML 本体は GitHub Pages（`https://kittchy.github.io/tmolus/reports/`）にあり、main に入るたびに `.github/workflows/pages.yml` が作り直すので、手で直すのは screenshot だけでよい。

| file | 中身 |
| --- | --- |
| `tools/report_samples.py` | report の HTML を書く `html` と、PNG を撮る `screenshots` |
| `docs/assets/report/summary-{en,ja}.png` | report の上端（score・session・よく間違える組み合わせ） |
| `docs/assets/report/timeline-{en,ja}.png` | timeline と alignment の先頭 |

## 手順

1. CLI を build する

   ```sh
   cargo build --release -p tmolus-cli
   ```

2. report の HTML を書く。`_site/` は commit しない（`.gitignore` 済み）

   ```sh
   uv run tools/report_samples.py html --out _site/reports
   ```

   - 音声は要らない。screenshot には音声の有無で変わる下端の再生 bar を写さない
   - 手元で音声つきの見た目を確かめたいときは `--audio data/ami/ES2004a/ES2004a.Mix-Headset.wav` を足す（`uv run tools/fetch_data.py ami` で取れる）

3. screenshot を撮る

   ```sh
   uv run tools/report_samples.py screenshots --site _site/reports
   ```

   - Chromium が無いと言われたら `uv run --with playwright==1.63.0 playwright install chromium` を一度だけ実行する
   - 既に別の Chromium があるときは `--chromium <実行 file>` で渡せる

4. 撮った 4 枚を Read で開いて見る。次を確かめる
   - 文字が切れていない。英語版は英語、日本語版は日本語の文言になっている
   - timeline の画像に、timeline の全体と alignment の先頭の数行が入っている
   - 画面の構成が変わって節が切れているなら、`take_screenshots` の clip の高さか撮る要素（`#timeline-section`）を直す

5. README を確かめる
   - README.md と README.ja.md の report の節の文と command が、今の report の画面と option に合っているか見る。直すなら両方を同じ PR で直す（`.claude/rules/docs.md`）
   - 画像の file 名を変えたときは、両方の README の link も直す。README は PyPI にも出るので、画像は `https://raw.githubusercontent.com/kittchy/tmolus/main/` から始まる絶対 URL で貼る

6. 差分を commit する。PNG だけが変わったなら、commit の題は `docs: README の report の screenshot を撮り直す` とする

## 決まりごと

- 音声（WAV）は commit しない。Pages では CI が AMI から取り、HTML と同じ folder に置いて再生させる
- AMI の data は CC BY 4.0。帰属表示は Pages の `index.html`（`tools/report_samples.py` の `INDEX_HTML`）に入れてある。消さない
- 画像は相対 path（`docs/assets/report/…`）で貼る
