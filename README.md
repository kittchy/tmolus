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

0.1.0 で測れるのは WER、CER、cpWER、cpCER です。時刻と話者分離の指標は、まだありません。

## install

| 使い方 | command |
| --- | --- |
| Python | `uv add tmolus`（または `pip install tmolus`） |
| CLI | `cargo install tmolus-cli`（binary 名は `tmolus`） |
| CLI（cargo なし） | [GitHub Releases](https://github.com/kittchy/tmolus/releases) から platform の file を落として展開する |
| Rust の library | `cargo add tmolus` |

Python の wheel には CLI は入っていません。

GitHub Releases の binary は Linux（x86_64、aarch64。musl で静的 link）、macOS（arm64、x86_64）、Windows（x86_64）向けです。0.1.0 より後の版から置いています。

crate 名と directory 名は違います。計算の crate `tmolus` は `crates/tmolus-core` に、CLI の crate `tmolus-cli` は `crates/tmolus-cli` にあります。

## クイックスタート

[`examples/`](examples) の入力で、文字の誤り（CER）と話者つきの誤り（cpCER）を測ります。

```python
import tmolus

result = tmolus.evaluate(
    "examples/ref.seglst.json",
    "examples/hyp.seglst.json",
    metrics=["cer", "cpcer"],
)
print(result["cpcer"].rate)  # 0.3114754098360656
print(result["cpcer"].signature)  # cpCER | tok=char | norm=none | tmolus 0.1.0
```

```console
$ tmolus score examples/ref.seglst.json examples/hyp.seglst.json --metrics cer,cpcer
metric    rate  errors   n  sub  del  ins
cer      8.20%       5  61    2    2    1
cpcer   31.15%      19  61    2    9    8

cer    CER | tok=char | norm=none | tmolus 0.1.0
cpcer  cpCER | tok=char | norm=none | tmolus 0.1.0
```

## ドキュメント

| 文書 | 内容 |
| --- | --- |
| [使い方](docs/usage.md) | Python と CLI（`evaluate`、`align`、`score`、`compare`、`convert`）、入力の渡し方、信頼区間と 2 つのモデルの比較 |
| [数え方の設定](docs/scoring.md) | 正規化、単語の区切り、CER の空白、signature の読み方 |
| [DER](docs/der.md) | 話者分離の指標、collar、評価区間（UEM） |
| [入力](docs/formats.md) | 読める形式と列の意味 |
| [他のツールとの違い](docs/comparison.md) | jiwer、MeetEval、ESPnet との数え方の差 |
| [開発](docs/development.md) | 構成、開発の command、リリース手順 |
| [PRD](docs/prd.html)・[DD](docs/dd.html) | 要件と設計 |

## License

[MIT](LICENSE-MIT) と [Apache-2.0](LICENSE-APACHE) のどちらかを選べます。
