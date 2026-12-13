# fuzz

入力の読み込みに壊れた文字列を与え、panic せず `Error` を返すことを確かめる。

| target | 読むもの |
| --- | --- |
| `seglst` `jsonl` `stm` `rttm` `ctm` `lhotse` | `io::parse` で読み、読めたら `validate` と `io::to_string` まで通す |
| `uem` | `Uem::parse` |

`seeds/<target>/` は最初に与える入力。`corpus/` と `artifacts/` は git に入れない。

## 手元で回す

nightly と cargo-fuzz が要る。

```sh
rustup toolchain install nightly
cargo install cargo-fuzz --locked
cargo +nightly fuzz run stm fuzz/corpus/stm fuzz/seeds/stm -- -max_total_time=60
```

CI（`.github/workflows/fuzz.yml`）は、core か `fuzz/` を変える PR で各 target を 30 秒ずつ回す。

## panic が見つかったら

1. `fuzz/artifacts/<target>/crash-*` に入力が残る。`cargo +nightly fuzz run <target> <file>` で再現する
2. 直したら、その入力を対象の形式の単体 test に足す
