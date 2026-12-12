---
paths:
  - "crates/**"
  - "Cargo.toml"
  - "clippy.toml"
---

# Rust の規約

compiler・rustfmt・clippy が見る書き方は、ここには書かない。ここに書くのは tmolus が自分で決めたことだけにする。
機械で守れるものは `Cargo.toml` の `[workspace.lints]` と `clippy.toml` に入れ、CI（`cargo clippy -- -D warnings`）で止める。

## 1. 本番コードはパニックしない

- `unwrap` / `expect` / `panic!` / `todo!` / `unimplemented!` / `dbg!` を使わず、`tmolus::Result` などの `Result` で返す。core・CLI・Python binding のどれも同じ
- テストでは使ってよい。`#[test]` 関数と `#[cfg(test)]` の中は `clippy.toml` で許している。`tests/` の helper 関数は file の先頭の `#![allow(..., reason = "...")]` で許す
- `#[allow]` には `reason = "..."` を必ず付ける
- 守らせ方: lint（`unwrap_used` ほか、`allow_attributes_without_reason`）

## 2. `unreachable!` と添字アクセス

- `unreachable!` は、同じ crate の中のコードだけで到達しないと言えるときに使い、なぜ到達しないかを message に書く。利用者の入力や引数で到達しうる所は `Error` で返す
- 添字（`v[i]`、`&s[a..b]`）は、長さが作り方で保証される所だけで使う。DP 表のように保証が読み取りにくい所は、なぜ範囲内かを 1 行書く
- 守らせ方: review。`indexing_slicing` は Levenshtein・Hungarian の算法が読みにくくなるので入れていない

## 3. Error の設計

- core の error は `tmolus::Error` の 3 種（`Format` / `MissingKey` / `Config`）に寄せる
- 外部 crate の error 型（`serde_json::Error`、`std::io::Error` など）は公開 API に出さず、`Error` に変換する
- message は英語で、小文字で始め、末尾に句点を付けない（[C-GOOD-ERR](https://rust-lang.github.io/api-guidelines/interoperability.html#c-good-err)）。何が・どこで（file 名、segment の番号、key）を含める
- 種類を足すときは、Python の例外（`crates/tmolus-py/src/lib.rs` の `to_py_err`）、`python/tmolus/_tmolus.pyi`、`docs/dd.html` を同じ PR で直す
- 守らせ方: review

## 4. 失敗しうる公開関数の doc

- `Result` を返す公開関数には `# Errors` 節を書き、どの variant をどんなときに返すかを書く（[C-FAILURE](https://rust-lang.github.io/api-guidelines/documentation.html#c-failure)）
- 守らせ方: lint（`missing_errors_doc`）

## 5. 公開 API の名前

crate `tmolus` は library として使われるので、[Rust API Guidelines](https://rust-lang.github.io/api-guidelines/checklist.html) に合わせる。

- 大文字小文字は RFC 430 に従う（C-CASE）
- 変換は `as_` / `to_` / `into_` を使い分ける（C-CONV）
- getter に `get_` を付けない（C-GETTER）
- 公開型は `Debug` を実装する（C-DEBUG）。`Clone` / `PartialEq` なども付けられるなら付ける（C-COMMON-TRAITS）
- Python API と同じ概念は同じ名前にする
- 守らせ方: review

## 6. コメントと doc

- 日本語で、今のコードが何をするかだけを書く。修正の経緯は書かない
- 公開 item には doc を必ず付ける
- 守らせ方: lint（`missing_docs`）と review

## 7. 重複

- 10 行を超える重複は、2 箇所目で共通化する
- CLI と Python binding で同じ処理は core に置く（例: `report::counts_json`）
- 守らせ方: review

## 8. Python binding（PyO3）の境界

- `tmolus-py` は、Python と Rust の型の変換と、例外への対応付けだけを行う。計算と入力の検証は core に置く
- core の `Error` から Python の例外への対応は `to_py_err` の 1 か所にまとめる
- 公開 API を変えたら `python/tmolus/_tmolus.pyi` も直す
- 守らせ方: review

## 9. core は出力しない

- core は stdout / stderr に書かない。利用者に知らせる事柄は戻り値（`warnings`）で返す
- 守らせ方: lint（core の `lib.rs` で `print_stdout` / `print_stderr` を deny）
