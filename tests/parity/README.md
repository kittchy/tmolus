# 突き合わせ test の data

既存ツールの出力と tmolus の件数を比べるための data です。
期待値は `tools/gen_parity.py` で作り、JSON として repo に入れます。
CI は JSON と比べるだけで、相手のツールは入れません。
比べる test は `crates/tmolus-core/tests/parity_*.rs` にあり、`cargo test` で走ります。

## 配置

| directory | 相手 | 入力 | 期待値 | data の出どころと license |
| --- | --- | --- | --- | --- |
| `jiwer/` | jiwer 4.0.0 | `cases.json` | `expected.json` | 自作。repo と同じ MIT OR Apache-2.0 |
| `meeteval/` | MeetEval 0.4.3 | `ref.*`、`hyp.*`（STM、SegLST、RTTM ほか） | `meeteval-cpwer/expected.json`（cpWER） | MeetEval v0.4.3 の `example_files`。MIT（`meeteval/LICENSE`） |
| `meeteval-cpwer/` | MeetEval 0.4.3 | `cases.json`（`meeteval/` と `ami/` の SegLST を指す） | `expected.json` | 自作。repo と同じ MIT OR Apache-2.0 |
| `ami/` | MeetEval 0.4.3 | `<会議>/ref.*`、`<会議>/vibevoice.*`（SegLST、RTTM、UEM） | `meeteval-cpwer/expected.json`（cpWER） | AMI Meeting Corpus から変換（CC BY 4.0）と、pyannote/AMI-diarization-setup（Apache-2.0）。詳細は `ami/README.md` |

## 期待値の作り方

```sh
uv run tools/gen_parity.py jiwer
uv run tools/gen_parity.py meeteval-cpwer
```

相手の版は script の中で固定しています。
版を上げるときは、期待値を作り直して差を確かめてから決めます。

## jiwer

### 形式

`cases.json` は `id`、`ref`、`hyp` を持つ case の list です。
1 case を、発話 1 つだけの 1 session として扱います。

`expected.json` は case ごとに次の 2 つを持ちます。

| key | jiwer の呼び方 | 比べる tmolus の設定 |
| --- | --- | --- |
| `wer` | `process_words(ref, hyp)`（既定の変換） | `wer`、normalizer は `none` |
| `cer_space_count` | `process_characters(ref, hyp)`（既定の変換） | `cer`、`cer_space="count"`、normalizer は `none` |

どちらも `n`（ref の token 数）、`errors`（S + D + I）、`substitutions`、`deletions`、`insertions` を持ちます。

### 一致を求めるもの

一致を求めるのは `n` と `errors` だけです。
S / D / I の内訳は、総数が同じでも実装の規則で変わるためです（DD 5.2）。
内訳は参考として記録しています。

`cer_space="count"` は、jiwer と同じく発話の両端の空白を数えず、間の空白は続いていても 1 つずつ数える前提です（`en_extra_spaces` が確かめます）。

### 分かっている差

次の差は、case に入れずにここへ記録します。

- **単語の区切り**: jiwer は 2 文字以上続く空白を半角 space 1 つにまとめ、半角 space だけで区切ります。そのため tab や全角空白（U+3000）が 1 つだけ挟まった `a\tb` は 1 単語になります。tmolus は Python の `str.isspace` が空白とする文字すべてで区切るので 2 単語です。MeetEval の区切り方に合わせた結果です。
- **ref が空のときの率**: jiwer は誤り率として挿入数を返します。tmolus は率を None にします（DD U6）。件数は同じなので、比べるのは件数だけです。

## MeetEval（cpWER）

`meeteval-cpwer/cases.json` は `id`、`ref`、`hyp` を持つ case の list です。
`ref` と `hyp` は `tests/parity/` からの相対 path の SegLST です。
期待値は `meeteval.wer.cpwer(ref, hyp)` を正規化なしで呼んだ結果で、session ごとに次を持ちます。

- `n`、`errors`、`substitutions`、`deletions`、`insertions`
- `assignment`（`[ref の話者, hyp の話者]` の組）、`unmatched_ref`、`unmatched_hyp`

今ある case では、内訳と話者の対応も MeetEval と一致するので、test はすべてを比べます。
MeetEval の SegLST は時刻を `"1.25"` のような文字列で書くので、tmolus は数値の文字列も秒として読みます（SegLST と JSONL の両方）。
tmolus は時刻をマイクロ秒に丸めるので、1 マイクロ秒未満しか違わない時刻は同じとみなします。MeetEval は Decimal のまま比べるので、そうした入力では発話の並びが変わることがあります。
