# 入力

CLI は拡張子で形式を決めます。指定するときは `--ref-format` / `--hyp-format`（`score`、`compare`、`align`、`report`）か `--from`（`convert`）を、Python では `tmolus.load(path, format=...)` を使います。列の解釈は MeetEval 0.4.3 の読み込みに合わせています。違う所は下に書きます。

| 形式 | 拡張子 | 読み | 書き | 持てる項目 |
| --- | --- | --- | --- | --- |
| [SegLST](https://github.com/fgnt/meeteval) | `.seglst.json`（`.json`） | ○ | ○ | すべて |
| JSONL（1 行に SegLST の segment 1 つ） | `.jsonl` | ○ | ○ | すべて |
| STM | `.stm` | ○ | ○ | すべて |
| RTTM | `.rttm` | ○ | ○ | `words` が無い。DER 専用 |
| CTM | `.ctm` | ○ | × | 話者の列が無い。1 file を 1 人とし、file 名から拡張子を除いたものを話者にする |
| Lhotse の SupervisionSet | 拡張子では決まらない（`--ref-format lhotse`、`format="lhotse"`） | ○ | × | すべて |

```json
{"session_id": "mtg-001", "speaker": "A",
 "start_time": 12.30, "end_time": 15.82,
 "words": "えっと来週の定例って何時からでしたっけ"}
```

`speaker` は cp 系・tcp 系の指標と DER で、`start_time` と `end_time` は tcp 系の指標・DER と、発話を並べるのに使います。時刻は秒で、数値か `"1.25"` のような数値の文字列で書きます（MeetEval は文字列で書きます）。中ではマイクロ秒の整数で持ちます。

## 単語ごとの時刻

SegLST と JSONL では、`words`、`start_time`、`end_time` を同じ長さの list にできます。tcp 系の指標は、時刻を推定せずにこの値を使います。ほかの指標は、単語を半角空白 1 つでつないだ text として扱います。

```json
{"session_id": "ES2004a", "speaker": "A", "start_time": [0.5, 0.92], "end_time": [0.9, 1.4],
 "words": ["okay", "let's"]}
```

## MeetEval の読み込みとの違い

- **STM**: end が begin より前の行は error です。6 列目の `<o,f0,male>` のような label は、MeetEval と同じく transcript の一部として読みますが、tmolus は警告を出します。採点の前に label を除いてください。sclite の記法（`IGNORE_TIME_SEGMENT_IN_SCORING`、`{ um / uh }`、`(farmer)`）は、ただの単語として読みます。
- **RTTM**: `SPEAKER` の行だけを読みます。ほかの type は飛ばし、警告を出します（MeetEval はすべての行を読みます）。
- **Lhotse**: manifest も `.jsonl` なので、形式の指定が要ります。gzip（`.jsonl.gz`）は先に解いてください。

列ごとの規則は [DD 3 章](../dd.html#formats) にあります。
