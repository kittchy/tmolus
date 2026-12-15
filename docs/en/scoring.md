# Scoring settings

How normalization, word splitting and spaces in CER work, and how to read the signature attached to every result.

## Normalization

The default is `none` (no change). The CLI's `--normalizer` and Python's `normalizer` accept names joined with `,`.

| Name | What it does |
| --- | --- |
| `none` | No change. Cannot be combined with other names |
| `nfkc` | Unicode NFKC normalization. Unifies full-width alphanumerics and half-width katakana |
| `lower` | Lowercases |
| `punct` | Removes punctuation (characters whose Unicode General Category starts with `P`). Same as jiwer 4.0.0's `RemovePunctuation`, apart from differences in Unicode versions |

They are always applied in the order `nfkc` → `lower` → `punct`, whatever order you give. The signature shows them as `norm=nfkc+lower+punct`.

```console
$ tmolus score examples/ref.seglst.json examples/hyp.seglst.json --metrics wer,cpwer --normalizer nfkc,lower,punct
```

```python
tmolus.wer("Hello, World!", "hello world", normalizer="nfkc,lower,punct").rate  # 0.0
```

Python's `normalizer` also accepts a function (the signature shows `norm=custom`).

## Word splitting

WER-family metrics split words on every character that Python's `str.isspace` treats as whitespace (same as MeetEval). Tabs and the ideographic space (U+3000) are separators too.
For Japanese WER, pass text already segmented with spaces. tmolus does not include a morphological analyzer.

## Spaces in CER

CER-family metrics do not count spaces by default (the signature shows `tok=char`).
`--cer-space count` (Python: `cer_space="count"`) counts each space as a character (the signature shows `tok=char+space`).
Spaces at both ends of an utterance are not counted, and consecutive spaces in between are each counted. This matches jiwer 4.0.0's CER.

## Reading the signature

Every setting that affects the result is shown, even when it is the default. Before comparing numbers, check that their signatures match.

```text
cpCER | tok=char+space | norm=nfkc+lower | tmolus 0.3.1
tcpWER | tok=word | norm=none | collar=5.0s | timing=ref:segment,hyp:word | tmolus 0.3.1
```

| Field | Meaning |
| --- | --- |
| First | Metric name |
| `tok` | Token unit. `word` (split on whitespace), `char` (characters excluding spaces), `char+space` (characters including spaces) |
| `norm` | Normalization. `none`, names joined with `+`, or `custom` for a function |
| `collar` | tcp metrics only. Seconds the hyp token times are widened on each side |
| `timing` | tcp metrics only. How token times were obtained on each side (see [Usage](usage.md#time-constrained-metrics-tcpwer--tcpcer)) |
| Last | tmolus version |

The DER and JER signatures have their own fields, described in [DER and JER](der.md).

The metric definitions are in [DD chapter 5](../dd.html#metrics) (Japanese).
