<div align="center">

<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/kittchy/tmolus/main/docs/assets/tmolus-logo-dark.png">
    <img alt="tmolus" src="https://raw.githubusercontent.com/kittchy/tmolus/main/docs/assets/tmolus-logo-light.png" width="360">
  </picture>
</h1>

**English** | [日本語](README.ja.md)

**Who said what, and when. Evaluate meeting speech recognition in a single call.**

[![CI](https://github.com/kittchy/tmolus/actions/workflows/ci.yml/badge.svg)](https://github.com/kittchy/tmolus/actions/workflows/ci.yml)
[![PyPI](https://img.shields.io/pypi/v/tmolus)](https://pypi.org/project/tmolus/)
[![crates.io](https://img.shields.io/crates/v/tmolus)](https://crates.io/crates/tmolus)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)
[![Python](https://img.shields.io/badge/python-3.12%2B-3776AB?logo=python&logoColor=white)](pyproject.toml)

WER / CER ・ cpWER / cpCER ・ tcpWER / tcpCER ・ ORC-WER / ORC-CER ・ DER ・ JER

</div>

## Why tmolus

For meeting transcripts, getting the words right is not enough. The speakers and timings must be right too.
Today, measuring these three takes three kinds of tools.

| What to measure | Tools today | Problem |
| --- | --- | --- |
| Word errors | sclite, jiwer | No speakers or timings |
| Speaker-attributed errors | MeetEval | No wheel on PyPI; every install builds C++ |
| Diarization errors | pyannote.metrics, md-eval | Many required dependencies. "collar" means values that differ by a factor of two between tools |

tmolus puts these into one package.

- **One-line install.** Just `uv add tmolus`. No compiler or required dependencies (the core is Rust, the wheel is abi3).
- **Conditions travel with the numbers.** Normalization and token units are attached to each result as a one-line signature.
- **From numbers back to causes.** Errors are reported in a form that leads back to the original utterances.
- **Japanese CER out of the box.** No space-segmentation preprocessing needed.
- **Numbers match MeetEval 0.4.3 and pyannote.metrics 4.3.0.** No new definitions; the same numbers, faster.

## Metrics

| Metric | What it counts | Fields it needs |
| --- | --- | --- |
| WER, CER | Word / character errors | `words` |
| cpWER, cpCER | Errors after mapping ref speakers to hyp speakers | `words`, `speaker` |
| tcpWER, tcpCER | Same as cp, but tokens can match only if their times overlap | `words`, `speaker`, times |
| ORC-WER, ORC-CER | Errors after assigning each ref utterance to the hyp speaker that fits best, ignoring ref speakers. Exact (`orcwer`) and greedy (`greedy-orcwer`) | `words`, `speaker` |
| DER | Diarization errors (miss, false alarm, confusion) in seconds | `speaker`, times |
| JER | Diarization error per ref speaker (1 − overlap / union), averaged over speakers | `speaker`, times |

Inputs can be SegLST, JSONL, STM, RTTM, CTM or Lhotse manifests. Any rate can come with a bootstrap confidence interval, and `compare` tells whether two models differ by more than chance. `report` writes the errors and a per-speaker timeline with DER bands into a single HTML file, and with `--embed-audio errors` it embeds the audio of the errors so the file plays on its own.

## Install

| Use | Command |
| --- | --- |
| Python | `uv add tmolus` (or `pip install tmolus`) |
| CLI | `cargo install tmolus-cli` (binary name: `tmolus`) |
| CLI (without cargo) | Download and extract the file for your platform from [GitHub Releases](https://github.com/kittchy/tmolus/releases) |
| Rust library | `cargo add tmolus` |

The Python wheel does not include the CLI.

GitHub Releases has binaries for Linux (x86_64, aarch64; statically linked with musl), macOS (arm64, x86_64) and Windows (x86_64), for versions after 0.1.0.

Crate names differ from directory names. The computation crate `tmolus` is in `crates/tmolus-core`, and the CLI crate `tmolus-cli` is in `crates/tmolus-cli`.

## Quick start

Measure character errors (CER) and speaker-attributed character errors (cpCER) on the inputs in [`examples/`](examples).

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

## HTML report

`tmolus report` writes the scores, the errors and a per-speaker timeline into one HTML file. Below is the report for the AMI meeting ES2004a transcribed by VibeVoice-ASR.

```console
$ tmolus report tests/parity/ami/ES2004a/ref.seglst.json tests/parity/ami/ES2004a/vibevoice.seglst.json \
    --metric cpwer --normalizer lower,punct --uem tests/parity/ami/ES2004a/ref.uem -o report.html
```

![Scores and frequent substitutions in the report](https://raw.githubusercontent.com/kittchy/tmolus/main/docs/assets/report/summary-en.png)

![Timeline with DER bands and the alignment in the report](https://raw.githubusercontent.com/kittchy/tmolus/main/docs/assets/report/timeline-en.png)

In the [sample reports](https://kittchy.github.io/tmolus/reports/), you can follow the alignment and play the meeting audio.

## Speed

On the same input, cpWER and tcpWER were compared with MeetEval 0.4.3, and DER with pyannote.metrics 4.3.0. How they were measured is in [Differences from other tools](docs/en/comparison.md#speed).

| Input | Metric | MeetEval API | tmolus API | MeetEval CLI | tmolus CLI |
| --- | --- | --: | --: | --: | --: |
| ES2004a x1 (2,615 words) | cpWER | 38.0 ms | 6.8 ms | 507.0 ms | 9.2 ms |
| ES2004a x1 (2,615 words) | tcpWER | 60.4 ms | 4.5 ms | 457.6 ms | 7.1 ms |
| ES2004a x4 (10,460 words) | cpWER | 432.0 ms | 64.7 ms | 870.0 ms | 65.2 ms |
| ES2004a x4 (10,460 words) | tcpWER | 320.2 ms | 15.2 ms | 770.9 ms | 20.2 ms |
| ES2004a x16 (41,840 words) | cpWER | 6.18 s | 456.7 ms | 6.58 s | 449.0 ms |
| ES2004a x16 (41,840 words) | tcpWER | 2.29 s | 44.1 ms | 2.58 s | 51.6 ms |

| Input | pyannote.metrics API | tmolus API | tmolus CLI |
| --- | --: | --: | --: |
| ES2004a x1 (260 utterances) | 128.9 ms | 1.1 ms | 3.5 ms |
| ES2004a x4 (1,040 utterances) | 1.56 s | 2.1 ms | 4.0 ms |
| ES2004a x16 (4,160 utterances) | 22.04 s | 7.4 ms | 11.3 ms |

Every row was checked to give the same values in both tools (error counts and ref word counts for cpWER and tcpWER, error rate for DER).

## Documentation

| Document | Contents |
| --- | --- |
| [Usage](docs/en/usage.md) | Python and CLI (`evaluate`, `align`, `score`, `compare`, `report`, `convert`), input types, tcpWER / tcpCER, ORC-WER, confidence intervals and comparing two models |
| [Scoring settings](docs/en/scoring.md) | Normalization, word splitting, spaces in CER, reading the signature |
| [DER and JER](docs/en/der.md) | Diarization metrics, collar, evaluation regions (UEM) |
| [Input](docs/en/formats.md) | Supported formats and fields, per-word timings |
| [Differences from other tools](docs/en/comparison.md) | How counting differs from jiwer, MeetEval and ESPnet; which tools the numbers match; how speed was measured |
| [Development](docs/en/development.md) | Architecture, development commands, release steps |
| [PRD](docs/prd.html), [DD](docs/dd.html) | Requirements and design (Japanese) |

## Acknowledgements

tmolus implements metrics defined by the tools and papers below, and its numbers are checked against theirs.
The exact and greedy ORC-WER code is translated from MeetEval. Its copyright notice is in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

| Tool | What tmolus follows |
| --- | --- |
| [MeetEval](https://github.com/fgnt/meeteval) | cpWER, tcpWER and ORC-WER, including how ties are broken. The ORC-WER code is translated from it |
| [pyannote.metrics](https://github.com/pyannote/pyannote-metrics) | DER and JER |
| [md-eval](https://github.com/nryant/dscore) (NIST) | DER |
| [jiwer](https://github.com/jitsi/jiwer) | WER and CER, punctuation removal |
| [kaldialign](https://github.com/pzelasko/kaldialign) | Which substitutions, deletions and insertions are counted when several alignments tie |

- T. von Neumann, C. Boeddeker, M. Delcroix, R. Haeb-Umbach. "MeetEval: A Toolkit for Computation of Word Error Rates for Meeting Transcription Systems." CHiME 2023. [doi:10.21437/CHiME.2023-6](https://doi.org/10.21437/CHiME.2023-6)
- T. von Neumann, C. Boeddeker, K. Kinoshita, M. Delcroix, R. Haeb-Umbach. "On Word Error Rate Definitions and their Efficient Computation for Multi-Speaker Speech Recognition Systems." ICASSP 2023. [doi:10.1109/ICASSP49357.2023.10094784](https://doi.org/10.1109/ICASSP49357.2023.10094784)
- H. Bredin. "pyannote.metrics: a toolkit for reproducible evaluation, diagnostic, and error analysis of speaker diarization systems." Interspeech 2017. [ISCA Archive](https://www.isca-archive.org/interspeech_2017/bredin17_interspeech.html)

To cite tmolus itself, use [CITATION.cff](CITATION.cff).

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
