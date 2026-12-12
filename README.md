<div align="center">

# tmolus

**誰が、いつ、何を言ったか。会議の音声認識を 1 回の呼び出しで評価する。**

[![CI](https://github.com/kittchy/tmolus/actions/workflows/ci.yml/badge.svg)](https://github.com/kittchy/tmolus/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)
[![Python](https://img.shields.io/badge/python-3.12%2B-3776AB?logo=python&logoColor=white)](pyproject.toml)
[![Rust](https://img.shields.io/badge/core-Rust-B7410E?logo=rust&logoColor=white)](crates/tmolus-core)

WER / CER ・ cpWER / cpCER ・ tcpWER / tcpCER ・ DER

</div>

> [!WARNING]
> 開発中です。まだ PyPI にも crates.io にも出していません。
> 下に書いた API と CLI は設計上の予定です（[DD](docs/dd.html)）。

## なぜ作るのか

会議の書き起こしは、文字が合っているだけでは足りません。発言者と時刻も合っている必要があります。
いまは、この 3 つを測るのに 3 種類の道具が要ります。

| 測りたいもの | いま使う道具 | 困ること |
| --- | --- | --- |
| 文字の誤り | sclite、jiwer | 話者と時刻を扱わない |
| 話者つきの誤り | MeetEval | install のたびに C++ の build が走る |
| 話者分離の誤り | pyannote.metrics、md-eval | 必須依存が多い。collar の意味がツールで 2 倍違う |

tmolus は、これを 1 つの package にまとめます。

- **1 行で入る。** `uv add tmolus` だけ。compiler も必須依存も要りません（core は Rust、wheel は abi3）。
- **1 回で全部測る。** 同じ入力から CER、cpCER、tcpCER、DER をまとめて出します。
- **条件が数字に付いてくる。** 正規化、文字の単位、collar を 1 行の signature として結果に付けます。
- **数字から原因に戻れる。** 誤りの位置を、元の発話に戻れる形で出します。
- **日本語の CER を標準で扱う。** 空白で区切る前処理は要りません。
- **数値は MeetEval 0.4.3 に合わせる。** 新しい定義は作らず、同じ数字を軽く出します。

## 指標を並べると、原因が見える

| 指標の出方 | 読み取れること |
| --- | --- |
| CER は低いが cpCER が高い | 文字は合っている。発言者を取り違えている |
| cpCER は低いが tcpCER が高い | 文字と発言者は合っている。時刻がずれている |
| DER は低いが cpCER が高い | 誰がいつ話したかは合っている。認識した文字が誤っている |
| cpCER は低いが DER が高い | 内容と発言者は合っている。発話の区間の切り方が粗い |

## 使い方（予定）

### Python

```python
import tmolus

result = tmolus.evaluate(
    "ref.seglst.json",
    "hyp.seglst.json",
    metrics=["cer", "cpcer", "tcpcer", "der"],
    collar=5,
)
print(result["tcpcer"])  # 全体の値
for s in result.sessions:  # session ごとの内訳
    print(s)

tmolus.cer("きょうはいい天気", "きょうはいい天気だ")
```

### CLI

```console
$ tmolus score ref.seglst.json hyp.seglst.json --metrics cer,cpcer,tcpcer,der --collar 5
$ tmolus align ref.seglst.json hyp.seglst.json --metric cpcer --only-errors
```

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
$ tmolus score ref.seglst.json hyp.seglst.json --metrics wer,cpwer --normalizer nfkc,lower,punct
```

```python
tmolus.wer(ref, hyp, normalizer="nfkc,lower,punct")
```

Python の `normalizer` には関数も渡せます（signature は `norm=custom`）。

### 単語の区切り

WER 系の指標は、Python の `str.isspace` が空白とする文字すべてで単語を区切ります（MeetEval と同じ）。tab や全角空白（U+3000）も区切りです。

jiwer 4.0.0 は半角 space だけで区切ります（2 文字以上続く空白は 1 つにまとめます）。そのため、tab や全角空白が 1 つだけ挟まった `a\tb` は、jiwer では 1 単語、tmolus では 2 単語になり、WER が合いません。jiwer の数字と比べるときは、入力の空白を半角 space に揃えてください。

### signature

結果に影響する設定は、既定値のままでも必ず出します。

```text
tcpCER | tok=char | norm=nfkc | collar=5.0s | tmolus 0.1.0
DER    | collar=0.50s(±0.25s) | overlap=include | tmolus 0.1.0
```

> [!NOTE]
> DER の collar は、pyannote.metrics と同じ「全幅の秒数」です。
> md-eval の `-c 0.25` を再現するときは `der_collar_width=0.5` と書きます。

## 入力

[SegLST](https://github.com/fgnt/meeteval) を中心に、JSONL、STM、RTTM、CTM を読みます。形式は拡張子で決めます。

```json
{"session_id": "mtg-001", "speaker": "A",
 "start_time": 12.30, "end_time": 15.82,
 "words": "えっと来週の定例って何時からでしたっけ"}
```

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

## License

[MIT](LICENSE-MIT) と [Apache-2.0](LICENSE-APACHE) のどちらかを選べます。
