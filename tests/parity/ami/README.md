# AMI の参照と仮説

AMI Meeting Corpus の会議ごとに、参照と仮説の text・話者区間を置いています。音声は置いていません（`uv run tools/fetch_data.py ami` で取れます）。

| file | 中身 | 出典と license |
| --- | --- | --- |
| `<会議>/ref.seglst.json` | 参照の書き起こし（話者・時刻つき） | AMI manual annotations 1.6.2 から変換。CC BY 4.0 |
| `<会議>/ref.rttm` | 参照の話者区間 | pyannote/AMI-diarization-setup の `only_words`（commit `67c2d53`）。Apache-2.0 |
| `<会議>/ref.uem` | 採点する範囲 | 同上 |
| `<会議>/vibevoice.seglst.json` | VibeVoice-ASR の仮説 | `tools/infer_vibevoice.py` で AMI の Mix-Headset 音声から生成 |
| `<会議>/vibevoice.rttm` | 上の仮説の話者区間 | 同上 |

## AMI Meeting Corpus の帰属表示

- 出典: AMI Meeting Corpus, University of Edinburgh ほか（https://groups.inf.ed.ac.uk/ami/corpus/ ）
- license: Creative Commons Attribution 4.0 International（https://creativecommons.org/licenses/by/4.0/ ）
- 変更点: NXT XML の単語注釈を lhotse 2.0.1 の `parse_ami_annotations` で発話にまとめ、SegLST（JSON）に変換しました。句読点と大文字小文字は残しています。仮説は AMI の音声を入力にしたモデルの出力です。

## pyannote/AMI-diarization-setup

`ref.rttm` と `ref.uem` は Apache License 2.0 の下で配布されているものを、変更せずに置いています。license 本文は `LICENSE-AMI-diarization-setup` にあります。

このディレクトリのファイルには、tmolus 本体の license（MIT OR Apache-2.0）ではなく、上の license が適用されます。
