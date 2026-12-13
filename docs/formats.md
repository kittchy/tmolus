# 入力


0.1.0 で読めるのは [SegLST](https://github.com/fgnt/meeteval) と JSONL です。CLI は拡張子（`.seglst.json`、`.jsonl`）で形式を決めます。

```json
{"session_id": "mtg-001", "speaker": "A",
 "start_time": 12.30, "end_time": 15.82,
 "words": "えっと来週の定例って何時からでしたっけ"}
```

`speaker` は cp 系の指標で、`start_time` は発話を並べるのに使います。`words` は文字列です（単語ごとの時刻を持つ list は、まだ読めません）。
