# Third-party notices

tmolus is licensed under MIT OR Apache-2.0.
Parts of it are based on the code listed below, which is used under its own license.

## MeetEval

- Source: <https://github.com/fgnt/meeteval> (v0.4.3)
- License: MIT
- Used in: `crates/tmolus-core/src/metric/orc.rs`.
  The exact and greedy ORC assignments are Rust translations of
  `meeteval/wer/matching/mimo_matching.h` and `meeteval/wer/matching/greedy_combination_matching.py`.

```text
MIT License

Copyright (c) 2023 Department of Communications Engineering University of Paderborn

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## kaldialign

- Source: <https://github.com/pzelasko/kaldialign> (v0.12.0)
- License: Apache-2.0 (full text in [LICENSE-APACHE](LICENSE-APACHE))
- Used in: the test helper `naive_counts` in `crates/tmolus-core/src/align/levenshtein.rs`,
  which follows `LevenshteinEditDistance`. It is test code and is not compiled into the library.

## Test data

The data under `tests/parity/` comes from MeetEval, the AMI Meeting Corpus, VoxConverse and pyannote.
Its sources and licenses are listed in [tests/parity/README.md](tests/parity/README.md).
