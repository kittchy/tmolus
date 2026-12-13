# Input

The CLI picks the format from the extension. Use `--ref-format` / `--hyp-format` (`score`, `compare`, `align`, `report`) or `--from` (`convert`) to specify it; in Python, `tmolus.load(path, format=...)`. Column meanings follow MeetEval 0.4.3's readers; the differences are noted below.

| Format | Extension | Read | Write | Fields it provides |
| --- | --- | --- | --- | --- |
| [SegLST](https://github.com/fgnt/meeteval) | `.seglst.json` (`.json`) | Yes | Yes | All |
| JSONL (one SegLST segment per line) | `.jsonl` | Yes | Yes | All |
| STM | `.stm` | Yes | Yes | All |
| RTTM | `.rttm` | Yes | Yes | No `words`: DER only |
| CTM | `.ctm` | Yes | No | No speaker column: one file is one speaker, named after the file without its extension |
| Lhotse SupervisionSet | Not decided by extension (`--ref-format lhotse`, `format="lhotse"`) | Yes | No | All |

```json
{"session_id": "mtg-001", "speaker": "A",
 "start_time": 12.30, "end_time": 15.82,
 "words": "えっと来週の定例って何時からでしたっけ"}
```

`speaker` is used by the cp and tcp metrics and DER, and `start_time` and `end_time` by the tcp metrics, DER and for ordering utterances. Times are seconds, as numbers or numeric strings such as `"1.25"` (MeetEval writes them as strings), and are held as integer microseconds.

## Per-word timings

In SegLST and JSONL, `words`, `start_time` and `end_time` can be lists of the same length. The tcp metrics then use these timings instead of estimating them, and the other metrics join the words with single spaces.

```json
{"session_id": "ES2004a", "speaker": "A", "start_time": [0.5, 0.92], "end_time": [0.9, 1.4],
 "words": ["okay", "let's"]}
```

## Differences from MeetEval's readers

- **STM**: a line whose end is before its begin is an error. A label in the sixth column, such as `<o,f0,male>`, is read as part of the transcript (as in MeetEval), but tmolus warns about it. Remove labels before scoring. sclite's notation (`IGNORE_TIME_SEGMENT_IN_SCORING`, `{ um / uh }`, `(farmer)`) is read as plain words.
- **RTTM**: only `SPEAKER` lines are read; other types are skipped with a warning (MeetEval reads every line).
- **Lhotse**: the manifest is also `.jsonl`, so the format must be given explicitly. Gzipped manifests (`.jsonl.gz`) must be decompressed first.

The column-by-column rules are in [DD chapter 3](../dd.html#formats) (Japanese).
