# DER and JER (speaker diarization)

Available from 0.2.0. Only `speaker`, `start_time` and `end_time` are needed; `words` is not, so RTTM can be used as input.

```python
result = tmolus.evaluate(ref, hyp, metrics=["der"], der_collar_width=0.5)
print(result["der"])  # DerScore(rate=..., miss=..., false_alarm=..., confusion=..., total=...)
```

```sh
tmolus score ref.seglst.json hyp.seglst.json --metrics der --der-collar-width 0.5
```

`report` takes the same options and draws where the miss, false alarm and confusion fall on a timeline ([Usage](usage.md#cli)).

- miss, false alarm, confusion and total are in "speaker × seconds". One second in which two people speak counts as two seconds.
- Time is not split into frames. It is summed exactly from utterance boundaries.
- Speakers are mapped one-to-one so that the total overlapping time is maximal (same as pyannote.metrics).
- `--der-overlap exclude` (Python: `der_overlap="exclude"`) removes from scoring the time where ref utterances overlap, including overlaps between utterances of the same speaker (same as pyannote.metrics' `skip_overlap=True`).

The meaning of "collar" differs by a factor of two between tools. Like pyannote.metrics, tmolus takes the **full width** in seconds, centered on each boundary.

| Width removed | tmolus | pyannote.metrics | md-eval |
| --- | --- | --- | --- |
| 0.25 s on each side of a boundary | `der_collar_width=0.5` | `collar=0.5` | `-c 0.25` |

The speaker mapping is decided on the time left after removing collars and overlaps (same as pyannote.metrics). md-eval decides it before removing them, so its numbers can differ on inputs where the mapping changes.

When utterances of the same speaker overlap (a warning is shown on load), the overlapping time is counted once per utterance (same as pyannote.metrics; md-eval counts it once). With `exclude`, that time is removed.

Zero-length utterances are ignored (same as pyannote.metrics). md-eval still puts collars around their boundaries.

## Evaluation regions (UEM)

Passing evaluation regions to `--uem` (Python: `uem=`) scores only those regions. Utterances that extend outside a region are cut at its edge.

```sh
tmolus score ref.rttm hyp.rttm --metrics der --uem eval.uem
```

```python
result = tmolus.evaluate(
    ref, hyp, metrics=["der"], uem={"ES2004a": [(0.0, 600.0), (620.0, 1049.72)]}
)
```

- A UEM file has one region per line: `<file> <channel> <begin> <end>`. A session can have several lines (overlapping regions are an error).
- The first column is compared with the session id as is. Unlike md-eval, tmolus does not strip parts of file names.
- Without a UEM, or for a session missing from the UEM, tmolus scores from the earliest start to the latest end of the ref and hyp utterances (same as pyannote.metrics and dscore). It warns about sessions missing from the UEM and UEM sessions missing from the ref.
- Without a UEM, md-eval scores only the extent of the ref utterances, so hyp utterances outside it are not counted as false alarms. When comparing with md-eval, pass the same UEM to both.
- The UEM only affects DER and JER. Passing it without selecting either is an error.

The signature shows the collar as both full width and per side, and how the evaluation region was chosen (`uem=given` with a UEM, `uem=extent` without), e.g. `DER | collar=0.50s(±0.25s) | overlap=include | uem=extent | tmolus 0.2.0`.

## JER

Available in the main branch (not in 0.2.0). JER (Jaccard error rate) averages an error rate per ref speaker, so errors on speakers who talk little are not buried under the ones who talk most. It follows pyannote.metrics 4.3.0's `JaccardErrorRate`.

```python
result = tmolus.evaluate(ref, hyp, metrics=["der", "jer"], der_collar_width=0.5)
print(result["jer"])  # JerScore(rate=..., speaker_count=...)
print(result.sessions[0]["jer"]["speakers"])  # reference, hypothesis, rate, ...
```

```sh
tmolus score ref.rttm hyp.rttm --metrics der,jer --der-collar-width 0.5
```

- Per ref speaker, the rate is (union − intersection) / union, where intersection is the time both the ref speaker and its mapped hyp speaker speak, and union is the time at least one of them speaks.
- `--der-collar-width`, `--der-overlap` and `--uem` apply to JER too. Speakers are mapped as in DER.
- A ref speaker with no mapped hyp speaker has a rate of 1. Extra hyp speakers are not counted.
- Overlaps between utterances of the same speaker are counted once (same as pyannote.metrics; unlike DER).
- The total averages over all ref speakers of all sessions. A session with no ref speaker has no rate (`None`); pyannote.metrics returns 1 there.
- When two speaker pairs overlap for exactly the same time, pyannote.metrics picks one by floating-point rounding, so its value can differ from tmolus.
