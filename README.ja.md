<div align="center">

<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/kittchy/tmolus/main/docs/assets/tmolus-logo-dark.png">
    <img alt="tmolus" src="https://raw.githubusercontent.com/kittchy/tmolus/main/docs/assets/tmolus-logo-light.png" width="360">
  </picture>
</h1>

[English](README.md) | **日本語**

**誰が、いつ、何を言ったか。会議の音声認識を 1 回の呼び出しで評価する。**

[![CI](https://github.com/kittchy/tmolus/actions/workflows/ci.yml/badge.svg)](https://github.com/kittchy/tmolus/actions/workflows/ci.yml)
[![PyPI](https://img.shields.io/pypi/v/tmolus)](https://pypi.org/project/tmolus/)
[![crates.io](https://img.shields.io/crates/v/tmolus)](https://crates.io/crates/tmolus)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)
[![Python](https://img.shields.io/badge/python-3.12%2B-3776AB?logo=python&logoColor=white)](pyproject.toml)

WER / CER ・ cpWER / cpCER ・ tcpWER / tcpCER ・ ORC-WER / ORC-CER ・ DER ・ JER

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
- **数値は MeetEval 0.4.3 と pyannote.metrics 4.3.0 に合わせる。** 新しい定義は作らず、同じ数字を軽く出します。

## 指標

| 指標 | 数えるもの | 要る項目 |
| --- | --- | --- |
| WER、CER | 単語・文字の誤り | `words` |
| cpWER、cpCER | ref と hyp の話者を対応させた後の誤り | `words`、`speaker` |
| tcpWER、tcpCER | cp 系と同じ。ただし時刻が重なる token どうしだけを結ぶ | `words`、`speaker`、時刻 |
| ORC-WER、ORC-CER | ref の話者を見ず、ref の発話ごとに最も合う hyp の話者へ割り当てた後の誤り。厳密版（`orcwer`）と greedy 版（`greedy-orcwer`） | `words`、`speaker` |
| DER | 話者分離の誤り（miss、false alarm、confusion）の秒数 | `speaker`、時刻 |
| JER | ref の話者ごとの話者分離の誤り（1 − 重なり / 和）の、話者についての平均 | `speaker`、時刻 |

入力は SegLST、JSONL、STM、RTTM、CTM、Lhotse の manifest を読めます。どの誤り率にも bootstrap の信頼区間を付けられ、`compare` で 2 つのモデルの差が偶然の範囲かを確かめられます。`report` は、誤りと、DER の帯を重ねた話者ごとの timeline を 1 つの HTML file に書き出します。`--embed-audio errors` を付けると誤りの区間の音声も埋め込み、HTML 1 つで再生できます。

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
print(result["cpcer"].signature)  # cpCER | tok=char | norm=none | tmolus 0.3.1
```

```console
$ tmolus score examples/ref.seglst.json examples/hyp.seglst.json --metrics cer,cpcer
metric    rate  errors   n  sub  del  ins
cer      8.20%       5  61    2    2    1
cpcer   31.15%      19  61    2    9    8

cer    CER | tok=char | norm=none | tmolus 0.3.1
cpcer  cpCER | tok=char | norm=none | tmolus 0.3.1
```

## HTML レポート

`tmolus report` は、score・誤り・話者ごとの timeline を 1 つの HTML に書き出します。下は、AMI の会議 ES2004a を VibeVoice-ASR で書き起こした結果の report です。

```console
$ tmolus report tests/parity/ami/ES2004a/ref.seglst.json tests/parity/ami/ES2004a/vibevoice.seglst.json \
    --metric cpwer --normalizer lower,punct --uem tests/parity/ami/ES2004a/ref.uem -o report.html
```

![report の score とよく間違える組み合わせ](https://raw.githubusercontent.com/kittchy/tmolus/main/docs/assets/report/summary-ja.png)

![report の DER の帯つき timeline と alignment](https://raw.githubusercontent.com/kittchy/tmolus/main/docs/assets/report/timeline-ja.png)

[report の例](https://kittchy.github.io/tmolus/reports/) では、alignment をたどり、会議の音声を再生できます。

## 速さ

同じ入力で、cpWER・tcpWER を MeetEval 0.4.3 と、DER を pyannote.metrics 4.3.0 と比べました。測り方は [他のツールとの違い](docs/ja/comparison.md#速さ) にあります。

| 入力 | 指標 | MeetEval API | tmolus API | MeetEval CLI | tmolus CLI |
| --- | --- | --: | --: | --: | --: |
| ES2004a x1 (2,615 語) | cpWER | 38.0 ms | 6.8 ms | 507.0 ms | 9.2 ms |
| ES2004a x1 (2,615 語) | tcpWER | 60.4 ms | 4.5 ms | 457.6 ms | 7.1 ms |
| ES2004a x4 (10,460 語) | cpWER | 432.0 ms | 64.7 ms | 870.0 ms | 65.2 ms |
| ES2004a x4 (10,460 語) | tcpWER | 320.2 ms | 15.2 ms | 770.9 ms | 20.2 ms |
| ES2004a x16 (41,840 語) | cpWER | 6.18 s | 456.7 ms | 6.58 s | 449.0 ms |
| ES2004a x16 (41,840 語) | tcpWER | 2.29 s | 44.1 ms | 2.58 s | 51.6 ms |

| 入力 | pyannote.metrics API | tmolus API | tmolus CLI |
| --- | --: | --: | --: |
| ES2004a x1 (260 発話) | 128.9 ms | 1.1 ms | 3.5 ms |
| ES2004a x4 (1,040 発話) | 1.56 s | 2.1 ms | 4.0 ms |
| ES2004a x16 (4,160 発話) | 22.04 s | 7.4 ms | 11.3 ms |

どの行も、両者の値（cpWER・tcpWER は誤り数と ref の単語数、DER は誤り率）が一致することを確かめています。

## ドキュメント

| 文書 | 内容 |
| --- | --- |
| [使い方](docs/ja/usage.md) | Python と CLI（`evaluate`、`align`、`score`、`compare`、`report`、`convert`）、入力の渡し方、tcpWER / tcpCER、ORC-WER、信頼区間と 2 つのモデルの比較 |
| [数え方の設定](docs/ja/scoring.md) | 正規化、単語の区切り、CER の空白、signature の読み方 |
| [DER と JER](docs/ja/der.md) | 話者分離の指標、collar、評価区間（UEM） |
| [入力](docs/ja/formats.md) | 読める形式と列の意味、単語ごとの時刻 |
| [他のツールとの違い](docs/ja/comparison.md) | jiwer、MeetEval、ESPnet との数え方の差、数字が一致するツール、速さの測り方 |
| [開発](docs/ja/development.md) | 構成、開発の command、リリース手順 |
| [PRD](docs/prd.html)・[DD](docs/dd.html) | 要件と設計 |

## 謝辞

tmolus は、次のツールと論文が定めた指標を実装し、数字がそれらと一致することを確かめています。
厳密版と greedy 版の ORC-WER の code は MeetEval を翻訳したものです。著作権表示は [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) にあります。

| ツール | tmolus が合わせているもの |
| --- | --- |
| [MeetEval](https://github.com/fgnt/meeteval) | cpWER、tcpWER、ORC-WER と、同点のときの選び方。ORC-WER の code はここから翻訳した |
| [pyannote.metrics](https://github.com/pyannote/pyannote-metrics) | DER と JER |
| [md-eval](https://github.com/nryant/dscore)（NIST） | DER |
| [jiwer](https://github.com/jitsi/jiwer) | WER と CER、句読点の除去 |
| [kaldialign](https://github.com/pzelasko/kaldialign) | alignment が同点のときに、置換・削除・挿入のどれとして数えるか |

- T. von Neumann, C. Boeddeker, M. Delcroix, R. Haeb-Umbach. "MeetEval: A Toolkit for Computation of Word Error Rates for Meeting Transcription Systems." CHiME 2023. [doi:10.21437/CHiME.2023-6](https://doi.org/10.21437/CHiME.2023-6)
- T. von Neumann, C. Boeddeker, K. Kinoshita, M. Delcroix, R. Haeb-Umbach. "On Word Error Rate Definitions and their Efficient Computation for Multi-Speaker Speech Recognition Systems." ICASSP 2023. [doi:10.1109/ICASSP49357.2023.10094784](https://doi.org/10.1109/ICASSP49357.2023.10094784)
- H. Bredin. "pyannote.metrics: a toolkit for reproducible evaluation, diagnostic, and error analysis of speaker diarization systems." Interspeech 2017. [ISCA Archive](https://www.isca-archive.org/interspeech_2017/bredin17_interspeech.html)

tmolus 自体を引用するときは [CITATION.cff](CITATION.cff) を使ってください。

## License

[MIT](LICENSE-MIT) と [Apache-2.0](LICENSE-APACHE) のどちらかを選べます。
