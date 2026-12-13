<div align="center">

# tmolus

**誰が、いつ、何を言ったか。会議の音声認識を 1 回の呼び出しで評価する。**

[![CI](https://github.com/kittchy/tmolus/actions/workflows/ci.yml/badge.svg)](https://github.com/kittchy/tmolus/actions/workflows/ci.yml)
[![PyPI](https://img.shields.io/pypi/v/tmolus)](https://pypi.org/project/tmolus/)
[![crates.io](https://img.shields.io/crates/v/tmolus)](https://crates.io/crates/tmolus)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)
[![Python](https://img.shields.io/badge/python-3.12%2B-3776AB?logo=python&logoColor=white)](pyproject.toml)

WER / CER ・ cpWER / cpCER

</div>

## なぜ作るのか

会議の書き起こしは、文字が合っているだけでは足りません。発言者と時刻も合っている必要があります。
いまは、この 3 つを測るのに 3 種類の道具が要ります。

| 測りたいもの | いま使う道具 | 困ること |
| --- | --- | --- |
| 文字の誤り | sclite、jiwer | 話者と時刻を扱わない |
| 話者つきの誤り | MeetEval | PyPI に wheel が無く、install のたびに C++ の build が走る |
| 話者分離の誤り | pyannote.metrics、md-eval | 必須依存が多い。collar の意味がツールで 2 倍違う |

tmolus は、これを 1 つの package にまとめます。

- **1 行で入る。** `uv add tmolus` だけ。compiler も必須依存も要りません（core は Rust、wheel は abi3）。
- **条件が数字に付いてくる。** 正規化と文字の単位を 1 行の signature として結果に付けます。
- **数字から原因に戻れる。** 誤りの位置を、元の発話に戻れる形で出します。
- **日本語の CER を標準で扱う。** 空白で区切る前処理は要りません。
- **数値は MeetEval 0.4.3 に合わせる。** 新しい定義は作らず、同じ数字を軽く出します。

0.1.0 で測れるのは WER、CER、cpWER、cpCER です。時刻と話者分離の指標は、まだありません（[0.1.0 に無いもの](#010-に無いもの)）。

## install

| 使い方 | command |
| --- | --- |
| Python | `uv add tmolus`（または `pip install tmolus`） |
| CLI | `cargo install tmolus-cli`（binary 名は `tmolus`） |
| Rust の library | `cargo add tmolus` |

Python の wheel には CLI は入っていません。

crate 名と directory 名は違います。計算の crate `tmolus` は `crates/tmolus-core` に、CLI の crate `tmolus-cli` は `crates/tmolus-cli` にあります。

## 使い方

下の例は、repo の [`examples/`](examples) にある 2 session の入力で動きます。
`mtg-001` は、hyp が 3 つ目の発話（A の「資料は送ります」）を別の話者 `spk1` にしている例です。文字はほぼ合っているので CER は低く、話者の取り違えで cpCER が上がります。

### Python

```python
import tmolus

result = tmolus.evaluate(
    "examples/ref.seglst.json",
    "examples/hyp.seglst.json",
    metrics=["cer", "cpcer"],
)
print(result["cpcer"].rate)  # 0.3114754098360656（全体の値）
print(result["cpcer"].signature)  # cpCER | tok=char | norm=none | tmolus 0.1.0
for s in result.sessions:  # session ごとの内訳
    print(s["session_id"], s["cpcer"]["rate"], s["cpcer"]["assignment"])
print(result.warnings)  # 採点は続けたが知らせたい事柄（str の list）

tmolus.cer("きょうはいい天気", "きょうはいい天気だ")
# Score(rate=0.125, errors=1, n=8, substitutions=0, deletions=0, insertions=1)
```

- `evaluate` の `metrics` に選べるのは `"wer"`、`"cer"`、`"cpwer"`、`"cpcer"` です。
- 全体の値（`result["cpcer"]`）は、全 session の件数を足してから割った率です。
- 話者の対応（ref の話者 → hyp の話者）は、`sessions` の cp 系の内訳にだけ載ります。`unmatched_ref`、`unmatched_hyp` は相手のいない話者です。
- `result.to_dict()` は `{"metrics", "sessions", "warnings"}` の `dict` を、`result.to_json()` は同じ中身の JSON を返します。
- ref の token 数が 0 のとき、`rate` は `None` です（件数は返します）。

入力には、file の path のほかに、`tmolus.load()` で読んだ `Segments`、SegLST と同じ形の `list[dict]`、session の id と文字列の `dict` も渡せます。

```python
tmolus.evaluate({"s1": "a b c"}, {"s1": "a x c"}, metrics=["wer"])["wer"].rate  # 0.333…
```

誤りの位置は `align()` で取り出せます。

```python
alignments = tmolus.align("examples/ref.seglst.json", "examples/hyp.seglst.json", metric="cpcer")
a = alignments[0]
print(a.session_id, a.assignment)  # mtg-001 {'A': 'spk0', 'B': 'spk1'}
print(next(op for op in a.ops if op["op"] != "match"))  # 最初の誤り
# {'op': 'sub', 'ref': [0, 14], 'hyp': [0, 14], 'ref_token': 'っ', 'hyp_token': 'か'}
```

`ref` と `hyp` の組は、session の中での segment の番号（入力の順）と、その segment の中での token の番号です。形式の詳細は [DD 8 章](docs/dd.html#align-json) にあります。

### CLI

```console
$ tmolus score examples/ref.seglst.json examples/hyp.seglst.json --metrics cer,cpcer
metric    rate  errors   n  sub  del  ins
cer      8.20%       5  61    2    2    1
cpcer   31.15%      19  61    2    9    8

cer    CER | tok=char | norm=none | tmolus 0.1.0
cpcer  cpCER | tok=char | norm=none | tmolus 0.1.0
```

`--per-session` で session ごとの行も出ます。`--format json` で JSON になります。

```console
$ tmolus align examples/ref.seglst.json examples/hyp.seglst.json --metric cpcer --only-errors
mtg-001   cpCER 55.2%   (S 1 / D 8 / I 7 / N 29)
 0.0s A     来週の定例って何時からでした[っ→か][-け-]
 5.3s A     [-資料は送ります-]
 5.4s spk1  {+資料は送ります+}

mtg-002   cpCER 9.4%   (S 1 / D 1 / I 1 / N 32)
 0.0s C  [t→T]hebudgetisready{+.+}
 2.6s D  great[-,-]sendittome

cpCER | tok=char | norm=none | tmolus 0.1.0
```

`[a→b]` は置換、`[-a-]` は削除、`{+a+}` は挿入です。`--session` で 1 session だけ、`--format json` で JSON を出します。

```console
$ tmolus convert examples/ref.seglst.json ref.jsonl
```

`convert` は SegLST と JSONL を相互に変換します。読み込み時と同じ検証を通します。

### 正規化

既定は `none`（何もしない）です。CLI の `--normalizer` と Python の `normalizer` は、`,` で区切って組み合わせられます。

| 名前 | 内容 |
| --- | --- |
| `none` | 何もしない。他と組み合わせられない |
| `nfkc` | Unicode の NFKC 正規化。全角英数と半角カナを揃える |
| `lower` | 小文字にする |
| `punct` | 句読点（Unicode の General Category が `P` で始まる文字）を消す。Unicode の版の差を除き、jiwer 4.0.0 の `RemovePunctuation` と同じ |

適用の順は、指定の順に依らず `nfkc` → `lower` → `punct` です。signature には `norm=nfkc+lower+punct` のように出ます。

```console
$ tmolus score examples/ref.seglst.json examples/hyp.seglst.json --metrics wer,cpwer --normalizer nfkc,lower,punct
```

```python
tmolus.wer("Hello, World!", "hello world", normalizer="nfkc,lower,punct").rate  # 0.0
```

Python の `normalizer` には関数も渡せます（signature は `norm=custom`）。

### 単語の区切り

WER 系の指標は、Python の `str.isspace` が空白とする文字すべてで単語を区切ります（MeetEval と同じ）。tab や全角空白（U+3000）も区切りです。
日本語の WER は、空白で分かち書きした text を渡してください。形態素解析は tmolus に入っていません。

### CER の空白

CER 系の指標は、既定では空白を数えません（signature は `tok=char`）。
`--cer-space count`（Python は `cer_space="count"`）で空白も 1 文字として数えます（signature は `tok=char+space`）。
このとき、発話の両端の空白は数えず、間の空白は続いていても 1 つずつ数えます。jiwer 4.0.0 の CER と同じです。

### DER（話者分離）

main の版で使えます（0.1.0 には入っていません）。`speaker`、`start_time`、`end_time` があれば、`words` は要りません。

```python
result = tmolus.evaluate(ref, hyp, metrics=["der"], der_collar_width=0.5)
print(result["der"])  # DerScore(rate=..., miss=..., false_alarm=..., confusion=..., total=...)
```

```sh
tmolus score ref.seglst.json hyp.seglst.json --metrics der --der-collar-width 0.5
```

- miss、false alarm、confusion、total は「話者 × 秒」です。2 人が同時に話した 1 秒は 2 秒と数えます。
- 時間は frame に区切らず、発話の端の時刻で厳密に足します。
- 話者の対応は、重なった時間の合計が最大になる 1 対 1 の対応です（pyannote.metrics と同じ）。
- `--der-overlap exclude`（Python は `der_overlap="exclude"`）で、ref の発話が重なる時間を採点から外します。同じ話者の発話どうしの重なりも外します（pyannote.metrics の `skip_overlap=True` と同じ）。

collar の意味は、ツールによって 2 倍違います。tmolus は pyannote.metrics と同じく、境界を中心とした**全幅**の秒数を取ります。

| 外す幅 | tmolus | pyannote.metrics | md-eval |
| --- | --- | --- | --- |
| 境界の前後 0.25 秒ずつ | `der_collar_width=0.5` | `collar=0.5` | `-c 0.25` |

話者の対応は、collar と重なりを外した後の範囲で決めます（pyannote.metrics と同じ）。md-eval は外す前の範囲で決めるので、対応が入れ替わる入力では数字がずれることがあります。

同じ話者の発話どうしが重なる入力（読み込み時に警告が出ます）では、重なった時間を発話の数だけ数えます（pyannote.metrics と同じ。md-eval は 1 回と数えます）。`exclude` のときはその時間を外します。

#### 評価区間（UEM）

`--uem`（Python は `uem=`）に評価区間を渡すと、その区間だけを採点します。区間の外にかかる発話は、区間の端で切って数えます。

```sh
tmolus score ref.rttm hyp.rttm --metrics der --uem eval.uem
```

```python
result = tmolus.evaluate(
    ref, hyp, metrics=["der"], uem={"ES2004a": [(0.0, 600.0), (620.0, 1049.72)]}
)
```

- UEM の file は `<file> <channel> <begin> <end>` を 1 行 1 区間で書きます。1 つの session に複数の行を書けます（重なる区間は error）。
- 1 列目は session の id とそのまま比べます。md-eval のように file 名の一部を削ることはしません。
- UEM が無いとき、または UEM に無い session は、ref と hyp の発話のうち最も早い始まりから最も遅い終わりまでを採点します（pyannote.metrics、dscore と同じ）。UEM に無い session と、ref に無い UEM の session は警告を出します。
- md-eval は UEM が無いと ref の発話の範囲だけを採点するので、ref の範囲の外にある hyp の発話を false alarm に数えません。md-eval と比べるときは、両方に同じ UEM を渡してください。
- UEM は DER だけに効きます。DER を選ばずに渡すと error です。

signature には全幅と片側の両方と、評価区間の取り方（UEM を渡したら `uem=given`、無ければ `uem=extent`）を出します（例: `DER | collar=0.50s(±0.25s) | overlap=include | uem=extent | tmolus 0.1.0`）。

### signature の読み方

結果に影響する設定は、既定値のままでも必ず出します。数字を比べるときは、signature が同じかを先に確かめてください。

```text
cpCER | tok=char+space | norm=nfkc+lower | tmolus 0.1.0
```

| 欄 | 意味 |
| --- | --- |
| 1 つ目 | 指標の名前 |
| `tok` | token の単位。`word`（空白で区切る）、`char`（空白を除いた文字）、`char+space`（空白も数える文字） |
| `norm` | 正規化。`none`、`+` でつないだ名前、関数なら `custom` |
| 最後 | tmolus の版 |

指標の定義は [DD 5 章](docs/dd.html#metrics) にあります。

## 入力

0.1.0 で読めるのは [SegLST](https://github.com/fgnt/meeteval) と JSONL です。CLI は拡張子（`.seglst.json`、`.jsonl`）で形式を決めます。

```json
{"session_id": "mtg-001", "speaker": "A",
 "start_time": 12.30, "end_time": 15.82,
 "words": "えっと来週の定例って何時からでしたっけ"}
```

`speaker` は cp 系の指標で、`start_time` は発話を並べるのに使います。`words` は文字列です（単語ごとの時刻を持つ list は、まだ読めません）。

## 他のツールとの違い

同じ入力でも、ツールによって数え方が違います。下の表は、各ツールの公式の source と文書を読んで確かめた違いです。

| | tmolus 0.1.0 | jiwer 4.0.0 | MeetEval 0.4.3 | ESPnet（v.202612 の `asr.sh`） |
| --- | --- | --- | --- | --- |
| 指標 | WER、CER、cpWER、cpCER | WER、CER（MER、WIL、WIP も） | WER、cpWER、ORC WER、MIMO WER、tcpWER など。CER は無い | WER、CER、TER（BPE の token） |
| 話者の扱い | cp 系は session ごとに話者を 1 対 1 で対応させる（Hungarian 法） | 扱わない | cp 系は session ごとに話者を 1 対 1 で対応させる（tmolus はこれに合わせている） | 扱わない。複数話者の分離 model では、発話ごとに出力と ref の最良の順列を選ぶ |
| alignment の cost（一致・挿入・削除・置換） | 0・1・1・1 | 0・1・1・1（rapidfuzz の Levenshtein） | 0・1・1・1（kaldialign） | 0・3・3・4（sclite） |
| 単語の区切り | `str.isspace` の空白すべて | 半角 space だけ（続く空白は 1 つにまとめる） | `str.split()`（空白すべて） | `str.split()` で区切り直して半角 space でつなぐ |
| CER の空白 | 既定は数えない。`count` で、両端を除き 1 つずつ数える | 両端を除き 1 つずつ数える | ― | 単語の間を `<space>` という 1 token として数える。続く空白は 1 つにまとめる |
| 既定の正規化 | なし | なし（空白の整理だけ） | なし。`--normalizer` で `lower,rm(.?!,)`、`chime6` などを選べる | recipe の `cleaner`（既定 `none`）と、非言語記号の除去 |
| ref が空のときの率 | `None` | 挿入数 | `None` | 確かめていない |
| install | abi3 の wheel | pure Python（rapidfuzz に依存） | sdist だけ。install 時に Cython と C++ の build が走る | toolkit 全体と SCTK（sclite） |

tmolus と数字が一致するもの:

- **jiwer**: WER と CER（`cer_space="count"`）の件数。[`tests/parity/jiwer/`](tests/parity/jiwer) で確かめています。
- **MeetEval**: cpWER の件数、内訳、話者の対応。[`tests/parity/meeteval-cpwer/`](tests/parity/meeteval-cpwer) で、MeetEval の example と AMI の 1 会議を使って確かめています。

一致しない条件と理由は [`tests/parity/README.md` の「分かっている差」](tests/parity/README.md#分かっている差) にあります。主なものは次のとおりです。

- **jiwer と単語の区切り**: tab や全角空白が 1 つだけ挟まった `a\tb` は、jiwer では 1 単語、tmolus では 2 単語です。jiwer と比べるときは、入力の空白を半角 space に揃えてください。
- **jiwer と ref が空のとき**: jiwer は挿入数を率として返し、tmolus は `None` を返します。件数は同じです。
- **MeetEval の WER**: MeetEval の WER は、1 session に発話が 2 つ以上あると error にします。tmolus は `start_time` の順につないで比べます。
- **ESPnet（sclite）**: alignment の cost が違うので、S / D / I の内訳が合わないことがあります。CER では、続く空白を 1 つにまとめる点も違います。ESPnet とは数字を突き合わせていません。

出典:
[jiwer 4.0.0 の transformations.py](https://github.com/jitsi/jiwer/blob/v4.0.0/src/jiwer/transformations.py)、
[process.py](https://github.com/jitsi/jiwer/blob/v4.0.0/src/jiwer/process.py)、
[MeetEval 0.4.3 の README](https://github.com/fgnt/meeteval/blob/v0.4.3/README.md)、
[normalizer.py](https://github.com/fgnt/meeteval/blob/v0.4.3/meeteval/wer/normalizer.py)、
[preprocess.py](https://github.com/fgnt/meeteval/blob/v0.4.3/meeteval/wer/preprocess.py)、
[PyPI の meeteval 0.4.3](https://pypi.org/project/meeteval/0.4.3/#files)、
[ESPnet の asr.sh](https://github.com/espnet/espnet/blob/v.202612/egs2/TEMPLATE/asr1/asr.sh)、
[tokenize_text.py](https://github.com/espnet/espnet/blob/v.202612/espnet2/bin/tokenize_text.py)、
[char_tokenizer.py](https://github.com/espnet/espnet/blob/v.202612/espnet2/text/char_tokenizer.py)、
[eval_perm_free_error.py](https://github.com/espnet/espnet/blob/v.202612/egs2/TEMPLATE/asr1/pyscripts/utils/eval_perm_free_error.py)、
[sclite の文書](https://github.com/usnistgov/SCTK/blob/master/doc/sclite.htm)

## 速さ

MeetEval 0.4.3 と同じ入力で、cpWER と tcpWER の実行時間を測りました。tmolus は main の版（tcpWER は 0.1.0 に入っていません）です。

| 入力 | 指標 | MeetEval API | tmolus API | MeetEval CLI | tmolus CLI |
| --- | --- | --: | --: | --: | --: |
| ES2004a x1 (2,615 語) | cpWER | 33.2 ms | 47.8 ms | 499.5 ms | 42.8 ms |
| ES2004a x1 (2,615 語) | tcpWER | 48.0 ms | 3.7 ms | 484.1 ms | 5.8 ms |
| ES2004a x4 (10,460 語) | cpWER | 365.8 ms | 642.8 ms | 751.1 ms | 643.4 ms |
| ES2004a x4 (10,460 語) | tcpWER | 303.8 ms | 13.9 ms | 700.2 ms | 17.0 ms |
| ES2004a x16 (41,840 語) | cpWER | 5.19 s | 2.81 s | 5.64 s | 2.76 s |
| ES2004a x16 (41,840 語) | tcpWER | 2.02 s | 35.9 ms | 2.52 s | 51.0 ms |

- **tcpWER** は、どの長さでも tmolus が速いです（API で 13〜56 倍）。
- **cpWER** は、x1・x4 では MeetEval が速く（API で 1.4〜1.8 倍）、x16 では tmolus が約 1.9 倍速いです。
- **CLI** は、MeetEval では Python の起動と import に毎回約 0.4 秒かかります。
- 誤り数と ref の単語数は、API と CLI のすべての行で両者が一致しています。

測り方:

- 入力は AMI ES2004a の参照と VibeVoice-ASR の仮説（[`tests/parity/ami/ES2004a/`](tests/parity/ami/ES2004a)）。xN は、この会議を時刻をずらして N 回並べた 1 session です。正規化はしていません。
- tcpWER の collar は 5 秒。MeetEval の時刻の推定は既定のままです。
- API は file の path を渡してから結果が返るまで、CLI は process の起動から結果を読み取るまでの時間です。1 回空回ししてから 5 回測った中央値です。
- machine: Intel Xeon @ 2.30GHz（cloud の VM、4 論理 core）、Linux、Python 3.13。tmolus は commit `6473f0a` を release build しました。

`uv run --reinstall-package tmolus tools/bench.py` で同じ表を作れます（手順は [`tools/README.md`](tools/README.md)）。

## 0.1.0 に無いもの

次のものは、まだありません。設計は [PRD](docs/prd.html) と [DD](docs/dd.html) にあります。

- tcpWER / tcpCER（時刻つきの指標）
- DER（話者分離の指標。main には入っています）
- STM、RTTM、CTM、Lhotse の読み込み
- 単語ごとの時刻を持つ入力
- 信頼区間
- HTML のレポート

## 構成

```mermaid
flowchart LR
    py["tmolus（Python）<br/>python/tmolus"] --> bind["tmolus-py<br/>PyO3 binding"]
    cli["tmolus-cli<br/>binary: tmolus"] --> core
    bind --> core["tmolus（crate）<br/>crates/tmolus-core<br/>計算のすべて"]
```

計算は `tmolus` crate（`crates/tmolus-core`）に 1 つだけあります。Python と CLI で数値がずれません。

```text
tmolus/
├── crates/
│   ├── tmolus-core/   # crate 名は tmolus。model、io、text、align、assign、metric、report
│   ├── tmolus-cli/    # command line（binary 名は tmolus）
│   └── tmolus-py/     # Python binding
├── python/tmolus/     # Python package と型 stub
├── tests/python/      # Python の test
├── tests/parity/      # 他のツールとの突き合わせの data
├── examples/          # README の例の入力
└── docs/              # PRD と DD
```

1 session の処理は次の順に流れます。

```mermaid
flowchart LR
    io[読み込みと検証] --> text[正規化と tokenize] --> assign[話者の対応] --> align[alignment] --> report[集計と signature]
```

設計の詳細は [PRD](docs/prd.html) と [DD](docs/dd.html) にあります。

## 開発

Rust（stable）と [uv](https://docs.astral.sh/uv/) を使います。Rust の規約は [.claude/rules/rust.md](.claude/rules/rust.md) にあります。

```console
$ cargo fmt --all --check
$ cargo clippy --workspace --all-targets -- -D warnings
$ cargo test --workspace

$ uv sync --no-install-project
$ uv run --no-sync maturin develop --uv
$ uv run --no-sync pytest
$ uv run --no-sync ruff check
$ uv run --no-sync ruff format --check
```

### リリース

`Cargo.toml` の `[workspace.package]` の version と、workspace 依存 `tmolus` の version を上げる PR を main に merge します。
[Release workflow](.github/workflows/release.yml) が build と install の確認をしてから `v<version>` の tag を作り、PyPI と crates.io に公開します。tag を手で打つ必要はありません。
build か install の確認で失敗したときは tag を作らないので、修正を main に入れたあと、main で Release workflow を手動実行（workflow_dispatch）すると同じ版で公開をやり直せます。
tag を作った後の公開で失敗したときは、その run の失敗した job を再実行します（公開済みの file と crate は飛ばします）。
tag が誤った commit を指しているときは、tag を消してから main で Release workflow を手動実行（workflow_dispatch）します。tag の ruleset が削除を禁止しているので、tag を消せるのは repo の admin だけです。
版を上げずに Cargo.toml だけを変えた push では公開しません。

## License

[MIT](LICENSE-MIT) と [Apache-2.0](LICENSE-APACHE) のどちらかを選べます。
