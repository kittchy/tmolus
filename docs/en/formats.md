# Input

0.1.0 reads [SegLST](https://github.com/fgnt/meeteval) and JSONL. The CLI picks the format from the extension (`.seglst.json`, `.jsonl`).

```json
{"session_id": "mtg-001", "speaker": "A",
 "start_time": 12.30, "end_time": 15.82,
 "words": "えっと来週の定例って何時からでしたっけ"}
```

`speaker` is used by the cp metrics, and `start_time` for ordering utterances. `words` is a string (lists with per-word timings cannot be read yet).
