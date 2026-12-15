# 数え方の設定

正規化、単語の区切り、CER の空白の扱いと、結果に付く signature の読み方です。

## 正規化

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

## 単語の区切り

WER 系の指標は、Python の `str.isspace` が空白とする文字すべてで単語を区切ります（MeetEval と同じ）。tab や全角空白（U+3000）も区切りです。
日本語の WER は、空白で分かち書きした text を渡してください。形態素解析は tmolus に入っていません。

## CER の空白

CER 系の指標は、既定では空白を数えません（signature は `tok=char`）。
`--cer-space count`（Python は `cer_space="count"`）で空白も 1 文字として数えます（signature は `tok=char+space`）。
このとき、発話の両端の空白は数えず、間の空白は続いていても 1 つずつ数えます。jiwer 4.0.0 の CER と同じです。

## signature の読み方

結果に影響する設定は、既定値のままでも必ず出します。数字を比べるときは、signature が同じかを先に確かめてください。

```text
cpCER | tok=char+space | norm=nfkc+lower | tmolus 0.3.1
tcpWER | tok=word | norm=none | collar=5.0s | timing=ref:segment,hyp:word | tmolus 0.3.1
```

| 欄 | 意味 |
| --- | --- |
| 1 つ目 | 指標の名前 |
| `tok` | token の単位。`word`（空白で区切る）、`char`（空白を除いた文字）、`char+space`（空白も数える文字） |
| `norm` | 正規化。`none`、`+` でつないだ名前、関数なら `custom` |
| `collar` | tcp 系だけ。hyp の token の時刻を前後に広げる秒数 |
| `timing` | tcp 系だけ。側ごとの token の時刻の求め方（[使い方](usage.md#時刻を見る指標tcpwer--tcpcer)） |
| 最後 | tmolus の版 |

DER と JER の signature の欄は [DER と JER](der.md) にあります。

指標の定義は [DD 5 章](../dd.html#metrics) にあります。
