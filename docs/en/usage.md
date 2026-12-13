# Usage

The examples below run on the two-session input in the repo's [`examples/`](../../examples).
In `mtg-001`, the hyp assigns the third utterance (A's "資料は送ります", "I'll send the materials") to another speaker, `spk1`. The characters are almost right, so CER is low, but the speaker mix-up raises cpCER.

## Python

```python
import tmolus

result = tmolus.evaluate(
    "examples/ref.seglst.json",
    "examples/hyp.seglst.json",
    metrics=["cer", "cpcer"],
)
print(result["cpcer"].rate)  # 0.3114754098360656 (overall)
print(result["cpcer"].signature)  # cpCER | tok=char | norm=none | tmolus 0.3.0
for s in result.sessions:  # per-session breakdown
    print(s["session_id"], s["cpcer"]["rate"], s["cpcer"]["assignment"])
print(result.warnings)  # things worth knowing that did not stop scoring (list of str)

tmolus.cer("きょうはいい天気", "きょうはいい天気だ")
# Score(rate=0.125, errors=1, n=8, substitutions=0, deletions=0, insertions=1)
```

- `metrics` in `evaluate` accepts `"wer"`, `"cer"`, `"cpwer"`, `"cpcer"`, `"tcpwer"`, `"tcpcer"`, `"orcwer"`, `"orccer"`, `"greedy-orcwer"`, `"greedy-orccer"`, `"der"` and `"jer"`. The tcp metrics need `collar` ([below](#time-constrained-metrics-tcpwer--tcpcer)); ORC-WER is [below](#scoring-without-speaker-labels-orc-wer); DER and JER are described in [DER and JER](der.md).
- The overall value (`result["cpcer"]`) is the rate after summing the counts of all sessions.
- The speaker mapping (ref speaker → hyp speaker) appears only in the per-session breakdown of cp metrics. `unmatched_ref` and `unmatched_hyp` list speakers without a counterpart.
- `result.to_dict()` returns a `dict` with `{"metrics", "sessions", "warnings"}`, and `result.to_json()` returns the same as JSON.
- When the ref has zero tokens, `rate` is `None` (the counts are still returned).

Besides file paths, inputs can be `Segments` read with `tmolus.load()`, a `list[dict]` shaped like SegLST, or a `dict` from session id to text.

```python
tmolus.evaluate({"s1": "a b c"}, {"s1": "a x c"}, metrics=["wer"])["wer"].rate  # 0.333…
```

`align()` returns where the errors are.

```python
alignments = tmolus.align("examples/ref.seglst.json", "examples/hyp.seglst.json", metric="cpcer")
a = alignments[0]
print(a.session_id, a.assignment)  # mtg-001 {'A': 'spk0', 'B': 'spk1'}
print(next(op for op in a.ops if op["op"] != "match"))  # first error
# {'op': 'sub', 'ref': [0, 14], 'hyp': [0, 14], 'ref_token': 'っ', 'hyp_token': 'か'}
```

Each `ref` and `hyp` pair is the segment index within the session (input order) and the token index within that segment. The format is described in [DD chapter 8](../dd.html#align-json) (Japanese).

## CLI

```console
$ tmolus score examples/ref.seglst.json examples/hyp.seglst.json --metrics cer,cpcer
metric    rate  errors   n  sub  del  ins
cer      8.20%       5  61    2    2    1
cpcer   31.15%      19  61    2    9    8

cer    CER | tok=char | norm=none | tmolus 0.3.0
cpcer  cpCER | tok=char | norm=none | tmolus 0.3.0
```

`--per-session` adds a row per session. `--format json` prints JSON.

```console
$ tmolus align examples/ref.seglst.json examples/hyp.seglst.json --metric cpcer --only-errors
mtg-001   cpCER 55.2%   (S 1 / D 8 / I 7 / N 29)
 0.0s A     来週の定例って何時からでした[っ→か][-け-]
 5.3s A     [-資料は送ります-]
 5.4s spk1  {+資料は送ります+}

mtg-002   cpCER 9.4%   (S 1 / D 1 / I 1 / N 32)
 0.0s C  [t→T]hebudgetisready{+.+}
 2.6s D  great[-,-]sendittome

cpCER | tok=char | norm=none | tmolus 0.3.0
```

`[a→b]` is a substitution, `[-a-]` a deletion and `{+a+}` an insertion. `--session` shows one session, and `--format json` prints JSON.

```console
$ tmolus report examples/ref.seglst.json examples/hyp.seglst.json --metric cpcer -o report.html
```

`report` writes the session list, the frequent substitutions, a timeline and the alignment into a single HTML file. The timeline puts the utterances on one lane per speaker and overlays the DER miss, false alarm and confusion as bands. It appears only when every utterance has a speaker and times. Pass the DER settings with the same `--der-collar-width`, `--der-overlap` and `--uem` as `score`. Open the file to view it; it makes no network requests. If a segment has `audio_path`, the report plays each utterance from that path, relative to the HTML file. An `audio_path` that is a URL such as `http://` is not used, because it would be a network request. If the audio cannot be opened, drop the file onto the page. With audio, clicking an utterance or a band in the timeline plays from there, and a vertical line marks the playback position. The page is in English; `--language ja` (`language="ja"` in Python) switches it to Japanese. In Python, `tmolus.report(ref, hyp, metric="cpcer")` returns the same HTML as a string.

```console
$ tmolus report ref.seglst.json hyp_a.seglst.json hyp_b.seglst.json --metric cpcer -o compare.html
```

With two hyps, the HTML compares them. You can narrow it down to errors that only one hyp makes, and it shows the difference in error rate (B − A) with its confidence interval. In Python, pass the second hyp as `hyp_b=`. The comparison has no timeline.

```console
$ tmolus report ref.seglst.json hyp.seglst.json --metric cpcer -o report.html --embed-audio errors
```

`--embed-audio errors` (`embed_audio="errors"` in Python) cuts only the utterances with errors and the DER error regions out of the WAV files and embeds them in the HTML. Share the single HTML file and others can listen to the errors without the audio files. `audio_path` is resolved relative to the folder of `-o`. In Python, pass the base folder as `audio_dir=` (the current directory if omitted). Only PCM and float WAV files can be embedded; an unreadable audio file is an error. For 16 kHz mono, each minute of embedded audio adds about 2.6 MB to the HTML.

```console
$ tmolus convert examples/ref.seglst.json ref.jsonl
```

`convert` converts between SegLST and JSONL, running the same validation as when reading.

## Time-constrained metrics (tcpWER / tcpCER)

tcpWER and tcpCER add one rule to cpWER and cpCER: a ref token and a hyp token can be matched or substituted only if their times overlap. They need `speaker`, `start_time` and `end_time`, and `--collar` (Python: `collar=`) is required.

```console
$ tmolus score examples/ref.seglst.json examples/hyp.seglst.json --metrics cpcer,tcpcer --collar 5
metric    rate  errors   n  sub  del  ins
cpcer   31.15%      19  61    2    9    8
tcpcer  31.15%      19  61    2    9    8

cpcer   cpCER | tok=char | norm=none | tmolus 0.3.0
tcpcer  tcpCER | tok=char | norm=none | collar=5.0s | timing=ref:segment,hyp:segment | tmolus 0.3.0
```

Token times are estimated as in MeetEval's default. Segments with [per-word timings](formats.md#per-word-timings) use those instead.

| Side | Token time (estimated) | Token time (per-word timings) |
| --- | --- | --- |
| ref | The utterance span, split in proportion to token length | The word span |
| hyp | The center of the same split span, widened by the collar on each side | The word span, widened by the collar on each side |

- tcpWER counts match MeetEval 0.4.3's tcpWER. MeetEval has no tcpCER; tcpCER splits the span into equal parts per character.
- `--collar` only affects the tcp metrics. DER uses `--der-collar-width`.
- `timing` in the signature shows, per side, whether times were estimated (`segment`), taken from per-word timings (`word`), or a mix (`mixed`, which MeetEval cannot reproduce).

## Scoring without speaker labels (ORC-WER)

ORC-WER ignores the ref speakers and assigns each ref utterance to one hyp speaker, choosing the assignment with the fewest errors. A speaker mix-up costs nothing, so the gap from cpWER shows how much of the error comes from speaker attribution. In `mtg-001`, the third utterance is assigned to `spk1`, and the error rate drops below cpCER.

```console
$ tmolus score examples/ref.seglst.json examples/hyp.seglst.json --metrics cpcer,orccer,greedy-orccer
metric           rate  errors   n  sub  del  ins
cpcer          31.15%      19  61    2    9    8
orccer          8.20%       5  61    2    2    1
greedy-orccer   8.20%       5  61    2    2    1

cpcer          cpCER | tok=char | norm=none | tmolus 0.3.0
orccer         orcCER | tok=char | norm=none | tmolus 0.3.0
greedy-orccer  greedy-orcCER | tok=char | norm=none | tmolus 0.3.0
```

| Metric | Assignment | Cost |
| --- | --- | --- |
| `orcwer`, `orccer` | Fewest errors (same as MeetEval's `orcwer`) | Grows with the product of each hyp speaker's token count. With 3 or more hyp speakers it often cannot be computed, and it returns an error when the table exceeds 100 million cells |
| `greedy-orcwer`, `greedy-orccer` | Starts from the cpWER mapping and moves utterances while errors decrease (same as MeetEval's `greedy_orcwer`). Errors can be higher than `orcwer` | About the same as cpWER. AMI ES2004a (17 minutes, 4 hyp speakers) takes about 0.1 seconds |

The per-session breakdown has `segment_assignment`: the hyp speaker for each ref segment, in input order. Segments without tokens are `None` (`null` in JSON).

```python
result = tmolus.evaluate("examples/ref.seglst.json", "examples/hyp.seglst.json", metrics=["orccer"])
result.sessions[0]["orccer"]["segment_assignment"]  # ['spk0', 'spk1', 'spk1']
```

## Confidence intervals and comparing two models

How much an error rate could vary is estimated by bootstrap, resampling sessions with replacement. Intervals use the percentile method, with 95% and random seed 12345 by default. The same seed gives the same interval. With only one session, no interval is computed and a warning is returned.

`score` shows intervals only with `--bootstrap N`. In Python, `evaluate(..., bootstrap=N)` makes `result["cpcer"].interval` a `(low, high)` tuple.

```console
$ tmolus score examples/ref.seglst.json examples/hyp.seglst.json --metrics cpcer --bootstrap 1000
metric    rate               ci  errors   n  sub  del  ins
cpcer   31.15%  [9.38%, 55.17%]      19  61    2    9    8

cpcer  cpCER | tok=char | norm=none | tmolus 0.3.0
ci: percentile bootstrap over sessions, confidence=0.95, resamples=1000, seed=12345
```

To compare two models, use `compare`. It uses the same resampled sessions for both hyps (paired bootstrap) and reports an interval for the difference B − A. If the interval does not include 0, the difference is unlikely to be chance. In the example below, hyp B is the ref itself, for illustration.

```console
$ tmolus compare examples/ref.seglst.json examples/hyp.seglst.json examples/ref.seglst.json --metrics cpcer
metric   hyp A  hyp B     B - A           ci (B - A)
cpcer   31.15%  0.00%  -31.15pt  [-55.17pt, -9.38pt]

cpcer  cpCER | tok=char | norm=none | tmolus 0.3.0
ci: paired percentile bootstrap over sessions, confidence=0.95, resamples=1000, seed=12345
```

```python
comparison = tmolus.compare("ref.stm", "model_a.stm", "model_b.stm", metrics=["cpwer"])
d = comparison["cpwer"]
print(d.difference, d.interval)  # B − A and its 95% interval
```

`compare` resamples 1000 times by default (change with `--bootstrap` / `bootstrap=`). A session in the ref but missing from one hyp is scored with that hyp empty, and a warning prefixed with `hyp A:` or `hyp B:` is returned.
