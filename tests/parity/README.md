# 突き合わせ test の data

既存ツールの出力と tmolus の件数を比べるための data です。
期待値は `tools/gen_parity.py` で作り、JSON として repo に入れます。
CI は JSON と比べるだけで、相手のツールは入れません。
比べる test は `crates/tmolus-core/tests/parity_*.rs` にあり、`cargo test` で走ります。

## 配置

| directory | 相手 | 入力 | 期待値 | data の出どころと license |
| --- | --- | --- | --- | --- |
| `jiwer/` | jiwer 4.0.0 | `cases.json` | `expected.json` | 自作。repo と同じ MIT OR Apache-2.0 |
| `meeteval/` | MeetEval 0.4.3 | `ref.*`、`hyp.*`（STM、SegLST、RTTM ほか） | `meeteval-cpwer/expected.json`（cpWER）、`meeteval-tcpwer/expected.json`（tcpWER） | MeetEval v0.4.3 の `example_files`。MIT（`meeteval/LICENSE`） |
| `meeteval-cpwer/` | MeetEval 0.4.3 | `cases.json`（`meeteval/` と `ami/` の SegLST を指す） | `expected.json` | 自作。repo と同じ MIT OR Apache-2.0 |
| `meeteval-tcpwer/` | MeetEval 0.4.3 | `cases.json`（`meeteval/`、`ami/`、`meeteval-tcpwer/` の SegLST を指す）、`word.*.seglst.json`（単語時刻つき） | `expected.json` | 自作。repo と同じ MIT OR Apache-2.0 |
| `meeteval-orcwer/` | MeetEval 0.4.3 | `cases.json`（`meeteval/`、`ami/`、`examples/`、`meeteval-orcwer/` の SegLST を指す）、`random.*.seglst.json`（乱数） | `expected.json` | 自作。repo と同じ MIT OR Apache-2.0 |
| `der/` | pyannote.metrics 4.3.0、md-eval-22.pl | `cases.json`（`der/`、`meeteval/`、`ami/`、`voxconverse/` の RTTM と UEM、repo の `examples/` の SegLST を指す）、`*.rttm`、`*.uem` | `expected.pyannote.json`、`expected.md-eval.json`（DER）、`expected.pyannote-jer.json`（JER） | 自作。repo と同じ MIT OR Apache-2.0 |
| `ami/` | MeetEval 0.4.3、pyannote.metrics 4.3.0、md-eval-22.pl | `<会議>/ref.*`、`<会議>/vibevoice.*`（SegLST、RTTM、UEM） | `meeteval-cpwer/expected.json`（cpWER）、`meeteval-tcpwer/expected.json`（tcpWER） | AMI Meeting Corpus から変換（CC BY 4.0）と、pyannote/AMI-diarization-setup（Apache-2.0）。詳細は `ami/README.md` |
| `voxconverse/` | pyannote.metrics 4.3.0 | `ref.rttm`、`pyannote31.rttm`（5 session） | `der/expected.pyannote.json` | VoxConverse（CC BY 4.0）と、pyannote/speaker-diarization-3.1 の公開推論結果（MIT）。詳細は `voxconverse/README.md` |

## 期待値の作り方

```sh
uv run tools/gen_parity.py jiwer
uv run tools/gen_parity.py meeteval-cpwer
uv run tools/gen_parity.py meeteval-tcpwer
uv run tools/gen_parity.py meeteval-orcwer
uv run tools/gen_parity.py pyannote-der
uv run tools/gen_parity.py pyannote-jer
uv run tools/gen_parity.py md-eval   # perl が要る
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

## MeetEval（tcpWER）

`meeteval-tcpwer/cases.json` は `id`、`ref`、`hyp`、`collar` を持つ case の list です。
`collar` は秒の文字列です。
期待値の形は cpWER と同じで、test も同じ項目を比べます。

入力は次の 3 組です。それぞれ collar 0・0.5・1・5 秒で採点します。

| 入力 | 確かめること |
| --- | --- |
| `meeteval/*.seglst.json` | 発話単位の時刻。session が 2 つ |
| `ami/ES2004a/` | 実際の会議（発話単位の時刻） |
| `meeteval-tcpwer/word.*.seglst.json` | 単語時刻つき。乱数で作った 2 session。同じ話者の単語の順が時刻と逆になる箇所と、空白を含む単語を含む |

期待値は `meeteval.wer.tcpwer` を正規化なしで呼んだ結果です。
呼び方は次のとおりです。

- 時刻は Decimal で読み、collar も `Decimal(collar)` で渡す。MeetEval は SegLST の file の時刻を Decimal にするため
- 単語時刻つきの SegLST は 1 単語 1 segment に展開し、ref・hyp とも pseudo word timing を `None` にする。MeetEval 0.4.3 は list の時刻をそのまま扱えないため。tmolus の単語時刻の扱い（DD 3 章・5.5）はこの呼び方と同じ結果になる

すべての case で、内訳と話者の対応まで MeetEval と一致します。

### 分かっている差

次の差は、case に入れずにここへ記録します。

- **話者の対応の同点**: 誤りの総数が同じになる話者の対応が複数あるとき、tmolus と MeetEval が別の対応を選ぶことがあります。総数は同じで、内訳と対応が変わります。cpWER でも同じです（PR #68 の乱数の入力で cpWER 152 組、tcpWER 15 組）。今の case には同点の入力を入れていません
- **時刻と collar を float で渡したとき**: MeetEval に float の時刻と collar を渡すと、丸め誤差のために境界が接する token の組が重なる扱いになることがあります（AMI ES2004a の collar 0.5 秒で誤りが 1853 から 1852 に減る）。tmolus は時刻をマイクロ秒の整数で比べるので、Decimal で渡した MeetEval と一致します。Decimal の時刻に float の collar を渡すと、MeetEval は TypeError で止まります
- **MeetEval の CLI**: MeetEval 0.4.3 の CLI に `--collar 0.5` のような小数を渡すと、Decimal と float を引けずに TypeError で止まります。期待値は API で作ります

## MeetEval（ORC-WER）

`meeteval-orcwer/cases.json` は `id`、`ref`、`hyp`、`algorithm` を持つ case の list です。
`algorithm` は厳密な `orcwer` か、近似の `greedy_orcwer` で、MeetEval の同じ名前の関数を正規化なしで呼びます。
期待値は session ごとに `n`、`errors`、`substitutions`、`deletions`、`insertions` と、ref の segment ごとの hyp の話者 `segment_assignment`（入力の順）を持ちます。
MeetEval は単語の無い segment にも stream の名前を入れますが、割り当てに意味が無いので `null` にしています。

| 入力 | 確かめること |
| --- | --- |
| `meeteval/*.seglst.json` | session が 2 つ。厳密版と greedy 版 |
| `examples/*.seglst.json` | repo の例。厳密版と greedy 版 |
| `ami/ES2004a/` | 実際の会議。greedy 版だけ。hyp の話者が 4 人で、厳密版は MeetEval でも計算できない（29 万 GB 要ると MemoryError） |
| `meeteval-orcwer/random.*.seglst.json` | 乱数で作った 60 session。ref・hyp の話者は 1〜3 人、単語の無い ref の segment を含む。厳密版と greedy 版 |

すべての case で、内訳と割り当てまで MeetEval と一致します。

### 分かっている差

- **greedy 版の初めの対応**: greedy 版は cpWER の話者の対応から始めるので、cpWER の対応が同点のとき MeetEval と別の対応から始まり、割り当てと誤りの総数が変わることがあります。乱数の入力 900 session で 1 session でした。今の case には入れていません

## DER と JER（pyannote.metrics・md-eval）

`der/cases.json` は次の key を持つ case の list です。

| key | 意味 |
| --- | --- |
| `id` | case の名前（`入力/uem=…/collar=…/重なりの扱い`） |
| `ref`、`hyp` | `tests/parity/` からの相対 path の RTTM か SegLST（`.json`） |
| `uem` | UEM の path。`null` なら UEM を渡さない |
| `collar_width` | collar の全幅（秒）。tmolus の `der_collar_width`、pyannote.metrics の `collar` にそのまま渡し、md-eval の `-c` には半分を渡す（DD U3） |
| `overlap` | `include` か `exclude`。pyannote.metrics は `skip_overlap`、md-eval は `-1` |
| `md_eval` | md-eval とも比べるか |

期待値は session ごとに `miss`、`false_alarm`、`confusion`、`total`（ref の発話時間の合計）を秒で持ちます。
test はこの 4 つを比べます。許容差は pyannote.metrics が 1 マイクロ秒、md-eval が 10 マイクロ秒（md-eval は小数 6 桁で出力する）です。

入力は次の 7 組です。それぞれ UEM の有無 × collar 0・0.5 秒 × include・exclude を採点します。`voxconverse/` と `examples/` は UEM が無いので、UEM なしだけです。

| 入力 | 確かめること |
| --- | --- |
| `der/u3.*` | DD 5.6 の計算例。collar の全幅と md-eval の片側の対応（U3） |
| `der/zero.*` | 長さ 0 の発話が collar を作らないこと |
| `meeteval/*.rttm` | session が 2 つ。長さ 0 の発話を含む |
| `ami/ES2004a/` | 実際の会議。UEM は `ref.uem` と 2 区間の `der/ami-two-spans.uem` |
| `der/random.*` | 乱数で作った 3 session。同じ話者の発話どうしの重なりを含む |
| `voxconverse/` | AMI 以外の多人数の会話（討論・ニュース）。5 session、話者 4〜13 人。仮説は pyannote 3.1 の公開推論結果 |
| `../../examples/*.seglst.json` | README の例。session が 2 つ |

pyannote.metrics には全 case を渡します。pyannote.core と scipy の版も固定し、`expected.pyannote.json` の `dependencies` に残します。RTTM の 1 行を 1 つの track にするので、同じ話者の発話どうしの重なりも残ります。

md-eval は次の理由で一部の case だけと比べます（`md_eval` が `true` の case）。

- UEM が無いと ref の発話の範囲だけを採点する（DD 5.6）。UEM のある case だけを比べる。`voxconverse/` は UEM が無いので比べない
- 同じ話者の発話どうしの重なりを 1 回と数える（DD 5.6）。`der/random.*` は比べない
- 長さ 0 の発話の境界にも collar を作る（DD 5.6）。`der/zero.*` は比べない。`meeteval/ref.rttm` にも 0 秒の長さ 0 の発話があるが、UEM（1〜4.5 秒）の外なので collar が採点に効かず、比べている
- 話者の対応を collar と `-1` を適用する前の範囲で決める（DD 5.6）。対応が入れ替わる入力は case に入れていない

比べる 16 case では、AMI ES2004a を含めて 4 つの秒数がすべて一致します（小数 6 桁まで）。

### JER

JER は同じ `cases.json` を pyannote.metrics の `JaccardErrorRate` で採点し、`expected.pyannote-jer.json` に session ごとの `speaker_count`（平均を取った ref の話者の数）と `speaker_error`（話者ごとの誤り率の合計）を書きます。
test はこの 2 つを比べ、全 52 case が一致します（許容差 1e-6）。

#### 分かっている差

- **話者の対応の同点**: 重なった時間がちょうど同じ組が 2 つあると、pyannote.metrics は float で足した値の丸めの差で片方を選ぶ。tmolus は整数の時刻で同点になり、別の組を選ぶことがある。小数 2 桁の乱数入力 1,600 session（collar 0・0.5 秒 × include・exclude）では 7 session がこれで食い違い、ほかは一致した。case には入れていない
- **ref の話者がいない session**: pyannote.metrics は率を 1 とし、tmolus は `None` にする。全体の値（話者の数と誤り率の合計）には効かない
