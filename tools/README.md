# tools

評価用のデータを取り、モデルで仮説を作る script です。どれも tmolus 本体の依存には入りません。依存は各 script の先頭（inline metadata）で版を固定しており、`uv run` で別の環境に入ります。

| script | すること |
| --- | --- |
| `fetch_data.py` | 公開データを取り、参照を SegLST・RTTM で書く。VoxConverse は公開されている仮説の RTTM も取る |
| `infer_vibevoice.py` | VibeVoice-ASR で仮説の SegLST・RTTM を書く。GPU 向け |
| `infer_pyannote_whisper.py` | pyannote と Whisper で仮説の SegLST・RTTM を書く。CPU でも動く |
| `bench.py` | cpWER・tcpWER を MeetEval 0.4.3 と、DER を pyannote.metrics 4.3.0 と、実行時間を比べる |
| `report_samples.py` | README と GitHub Pages に載せる `tmolus report` の例を作り、screenshot を撮る |

音声と仮説は `data/` に置き、commit しません（`.gitignore` 済み）。

## 手順: AMI の 1 会議で仮説を作る

1. データを取る。既定は ES2004a（約 17 分、音声は約 30 MB）です。

   ```sh
   uv run tools/fetch_data.py ami
   ```

   `data/ami/ES2004a/` に音声、`ref.seglst.json`、`ref.rttm`、`ref.uem` ができます。

2. GPU で VibeVoice-ASR を回す。

   ```sh
   uv run tools/infer_vibevoice.py data/ami/ES2004a/ES2004a.Mix-Headset.wav \
       --session-id ES2004a --out data/ami/ES2004a/vibevoice
   ```

   - 重みは BF16 で約 16 GB です。VRAM 16 GB には載らないので、既定で 4 bit（NF4）に量子化して読みます
   - VRAM が足りないときは `--chunk 64000` を足します。音声 tokenizer を細かく区切ります
   - 8 bit で精度を上げたいときは `--quant 8bit` にします。VRAM は約 9 GB 使う見込みです（未計測）
   - Windows で PyPI の torch を入れると CPU 版になります。CUDA 版の torch を入れた環境で動かしてください

3. 比較用に pyannote と Whisper も回す（任意）。

   ```sh
   HF_TOKEN=... uv run tools/infer_pyannote_whisper.py \
       data/ami/ES2004a/ES2004a.Mix-Headset.wav \
       --session-id ES2004a --out data/ami/ES2004a/pyannote_whisper --device cuda
   ```

   `pyannote/speaker-diarization-community-1` は gated です。Hugging Face で利用条件に同意してから token を渡します。

4. MeetEval 0.4.3 で基準値を取る（任意）。tmolus と突き合わせるときの比較相手です。

   ```sh
   cd data/ami/ES2004a
   N='lower,rm([^a-z0-9 ])'
   M='uvx --from meeteval==0.4.3 --with simplejson'
   $M meeteval-wer cpwer -r ref.seglst.json -h vibevoice.seglst.json --normalizer "$N"
   $M meeteval-wer tcpwer -r ref.seglst.json -h vibevoice.seglst.json --collar 5 --normalizer "$N"
   $M meeteval-der md_eval_22 -r ref.rttm -h vibevoice.rttm --collar 0.25 --uem ref.uem
   ```

   - MeetEval 0.4.3 は、結果を書くのに `simplejson` を使うのに依存に入れていません。そのため `--with simplejson` が要ります
   - DER は初回に `md-eval-22.pl` を GitHub から取ります。実行には perl が要ります

## 手順: VoxConverse の参照と仮説を取り直す

`tests/parity/voxconverse/` の RTTM を取り直します。仮説は pyannote/speaker-diarization-3.1 が公開している推論結果なので、推論は要りません。

```sh
HF_TOKEN=... uv run tools/fetch_data.py voxconverse
```

- pyannote/speaker-diarization-3.1 は gated です。Hugging Face で利用条件に同意してから token を渡します
- 既定の 5 session では、切り出した仮説の sha256 を確かめます。公開 file が差し替わっていたら止まります

## 手順: MeetEval と速さを比べる

```sh
uv run --reinstall-package tmolus tools/bench.py
```

- tmolus は repo の source を release build して入れます。`--reinstall-package tmolus` を外すと、前に build したものを使い回すことがあります
- CLI は `cargo build --release` で作った `target/release/tmolus` を使います。script が build も行います
- 入力は `tests/parity/ami/ES2004a/` です。`--scales 1,4,16` で会議を並べる回数を、`--repeat` で測る回数を変えられます
- API と CLI のどれかで、値が相手のツールと食い違ったら、測るのをやめて止まります
- 結果は README に貼れる markdown の表で出ます。CI では動かしません

## 手順: README の report の例を作り直す

`.claude/skills/report-samples/SKILL.md` に書いてあります。GitHub Pages の HTML は、main に入るたびに `.github/workflows/pages.yml` が同じ script で作ります。

## 出典と license

- AMI Meeting Corpus: CC BY 4.0（https://groups.inf.ed.ac.uk/ami/download ）
- 話者分離の参照: pyannote/AMI-diarization-setup の `only_words`（Apache-2.0）
- MeetEval の example_files: MIT（`tests/parity/meeteval/`）
- VoxConverse の参照: CC BY 4.0（https://github.com/joonson/voxconverse 、`tests/parity/voxconverse/`）
- pyannote/speaker-diarization-3.1 の推論結果: MIT（https://huggingface.co/pyannote/speaker-diarization-3.1 、`tests/parity/voxconverse/`）
