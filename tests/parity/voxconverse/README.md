# VoxConverse の参照と仮説

VoxConverse test の 5 session について、参照と仮説の話者区間を置いています。音声は置いていません。
書き起こしは VoxConverse に無いので、DER の突き合わせだけに使います。

| file | 中身 | 出典と license |
| --- | --- | --- |
| `ref.rttm` | 参照の話者区間（`aepyx`、`aggyz`、`aiqwk`、`aorju`、`auzru`） | joonson/voxconverse の `test/<session>.rttm`（commit `24bf60b`、v0.3）を、変更せずにつないだもの。CC BY 4.0 |
| `pyannote31.rttm` | pyannote/speaker-diarization-3.1 の推論結果 | 同 model の `reproducible_research/VoxConverse.SpeakerDiarization.Benchmark.test.rttm` から上の 5 session の行を、変更せずに切り出したもの。MIT |

どちらも `HF_TOKEN=... uv run tools/fetch_data.py voxconverse` で取り直せます。
pyannote/speaker-diarization-3.1 は gated なので、Hugging Face で利用条件に同意した token が要ります。

## VoxConverse の帰属表示

- 出典: VoxConverse, Joon Son Chung, Jaesung Huh, Arsha Nagrani, Triantafyllos Afouras, Andrew Zisserman. "Spot the conversation: speaker diarisation in the wild", Interspeech 2020（https://github.com/joonson/voxconverse ）
- license: Creative Commons Attribution 4.0 International（https://creativecommons.org/licenses/by/4.0/ ）
- 変更点: session ごとの RTTM を 1 つの file につないだだけで、行は変えていません

## pyannote/speaker-diarization-3.1

`pyannote31.rttm` は https://huggingface.co/pyannote/speaker-diarization-3.1 が model card で MIT License として公開している推論結果です。この model の repo には LICENSE の file が無く、license は model card の metadata（`license: mit`）にだけ書かれています。

このディレクトリのファイルには、tmolus 本体の license（MIT OR Apache-2.0）ではなく、上の license が適用されます。
