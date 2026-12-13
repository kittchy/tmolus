# Differences from other tools

Tools count differently even on the same input. The table below lists differences checked against each tool's official source code and documentation.

| | tmolus 0.2.0 | jiwer 4.0.0 | MeetEval 0.4.3 | ESPnet (`asr.sh` in v.202612) |
| --- | --- | --- | --- | --- |
| Metrics | WER, CER, cpWER, cpCER, tcpWER, tcpCER, DER | WER, CER (also MER, WIL, WIP) | WER, cpWER, ORC WER, MIMO WER, tcpWER and more. No CER | WER, CER, TER (BPE tokens) |
| Speakers | cp and tcp metrics map speakers one-to-one per session (Hungarian method) | Not handled | cp metrics map speakers one-to-one per session (tmolus follows this) | Not handled. For multi-speaker separation models, picks the best permutation of outputs and refs per utterance |
| Alignment cost (match, insertion, deletion, substitution) | 0, 1, 1, 1 | 0, 1, 1, 1 (rapidfuzz Levenshtein) | 0, 1, 1, 1 (kaldialign) | 0, 3, 3, 4 (sclite) |
| Word splitting | All whitespace per `str.isspace` | ASCII space only (consecutive spaces collapse to one) | `str.split()` (all whitespace) | Re-split with `str.split()` and joined with ASCII spaces |
| Spaces in CER | Not counted by default. With `count`, each is counted except at both ends | Each is counted except at both ends | ― | Counted as one `<space>` token between words. Consecutive spaces collapse to one |
| Default normalization | None | None (only whitespace cleanup) | None. `--normalizer` offers `lower,rm(.?!,)`, `chime6` and more | The recipe's `cleaner` (default `none`) and removal of non-linguistic symbols |
| Rate when the ref is empty | `None` | Number of insertions | `None` | Not checked |
| Install | abi3 wheel | Pure Python (depends on rapidfuzz) | sdist only. Builds Cython and C++ on install | Whole toolkit plus SCTK (sclite) |

Where tmolus matches other tools exactly:

- **jiwer**: WER and CER (`cer_space="count"`) counts, checked in [`tests/parity/jiwer/`](../../tests/parity/jiwer).
- **MeetEval**: cpWER counts, breakdown and speaker mapping, checked in [`tests/parity/meeteval-cpwer/`](../../tests/parity/meeteval-cpwer) with MeetEval's examples and one AMI meeting.
- **MeetEval**: tcpWER counts, breakdown and speaker mapping, checked in [`tests/parity/meeteval-tcpwer/`](../../tests/parity/meeteval-tcpwer) with the same inputs plus inputs with per-word timings.
- **MeetEval**: ORC-WER (`orcwer`, `greedy-orcwer`) counts, breakdown and per-segment assignment, checked in [`tests/parity/meeteval-orcwer/`](../../tests/parity/meeteval-orcwer). The AMI meeting is checked only with `greedy-orcwer`, because the exact `orcwer` cannot be computed for it by MeetEval either.
- **pyannote.metrics 4.3.0 and md-eval**: DER miss, false alarm and confusion, checked in [`tests/parity/der/`](../../tests/parity/der). All cases match pyannote.metrics. md-eval is compared only on the cases that avoid the differences listed in [DER and JER](der.md), AMI ES2004a included, and those match.
- **pyannote.metrics 4.3.0 (JER)**: the number of ref speakers and the sum of per-speaker rates, on the same cases in [`tests/parity/der/`](../../tests/parity/der). All cases match.

Cases that do not match, and why, are listed under "Known differences" in [`tests/parity/README.md`](../../tests/parity/README.md#分かっている差) (Japanese). The main ones:

- **jiwer and word splitting**: `a\tb`, with a single tab or ideographic space, is one word in jiwer and two words in tmolus. When comparing with jiwer, normalize whitespace in the input to ASCII spaces.
- **jiwer with an empty ref**: jiwer returns the number of insertions as the rate, while tmolus returns `None`. The counts are the same.
- **MeetEval's WER**: MeetEval's WER raises an error when a session has two or more utterances. tmolus joins them in `start_time` order.
- **ESPnet (sclite)**: Because the alignment costs differ, the S / D / I breakdown can differ. For CER, it also collapses consecutive spaces. tmolus has not been checked against ESPnet's numbers.

Sources:
[jiwer 4.0.0 transformations.py](https://github.com/jitsi/jiwer/blob/v4.0.0/src/jiwer/transformations.py),
[process.py](https://github.com/jitsi/jiwer/blob/v4.0.0/src/jiwer/process.py),
[MeetEval 0.4.3 README](https://github.com/fgnt/meeteval/blob/v0.4.3/README.md),
[normalizer.py](https://github.com/fgnt/meeteval/blob/v0.4.3/meeteval/wer/normalizer.py),
[preprocess.py](https://github.com/fgnt/meeteval/blob/v0.4.3/meeteval/wer/preprocess.py),
[meeteval 0.4.3 on PyPI](https://pypi.org/project/meeteval/0.4.3/#files),
[ESPnet asr.sh](https://github.com/espnet/espnet/blob/v.202612/egs2/TEMPLATE/asr1/asr.sh),
[tokenize_text.py](https://github.com/espnet/espnet/blob/v.202612/espnet2/bin/tokenize_text.py),
[char_tokenizer.py](https://github.com/espnet/espnet/blob/v.202612/espnet2/text/char_tokenizer.py),
[eval_perm_free_error.py](https://github.com/espnet/espnet/blob/v.202612/egs2/TEMPLATE/asr1/pyscripts/utils/eval_perm_free_error.py),
[sclite documentation](https://github.com/usnistgov/SCTK/blob/master/doc/sclite.htm)

## Speed

The speed tables in the README were measured as follows.

- Input: the AMI ES2004a reference and a VibeVoice-ASR hypothesis ([`tests/parity/ami/ES2004a/`](../../tests/parity/ami/ES2004a)). xN is one session made of N copies of this meeting, shifted in time. No normalization.
- tcpWER collar: 5 seconds. MeetEval's timing estimation is left at its default.
- DER input: the RTTM and UEM of the same meeting (`ref.rttm`, `vibevoice.rttm`, `ref.uem`). Collar 0.5 s full width (0.25 s on each side of a boundary), overlaps included in scoring. For pyannote.metrics, timing starts from reading the files and building `Annotation`s.
- MeetEval's DER (which calls md-eval-22.pl) was not measured.
- API timings run from passing file paths to getting the result; CLI timings from starting the process to reading the result. Median of 5 runs after one warm-up run.
- Machine: Intel Xeon @ 2.10GHz (cloud VM, 4 logical cores), Linux, Python 3.13. tmolus was a release build of PR #96.

`uv run --reinstall-package tmolus tools/bench.py` reproduces the tables (see [`tools/README.md`](../../tools/README.md), Japanese).
