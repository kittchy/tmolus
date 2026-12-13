# 開発

## 構成

```mermaid
flowchart LR
    py["tmolus（Python）<br/>python/tmolus"] --> bind["tmolus-py<br/>PyO3 binding"]
    cli["tmolus-cli<br/>binary: tmolus"] --> core
    bind --> core["tmolus（crate）<br/>crates/tmolus-core<br/>計算のすべて"]
```

計算は `tmolus` crate（`crates/tmolus-core`）に 1 つだけあります。Python と CLI で数値がずれません。

```text
tmolus/
├── crates/
│   ├── tmolus-core/   # crate 名は tmolus。model、io、text、align、assign、metric、report
│   ├── tmolus-cli/    # command line（binary 名は tmolus）
│   └── tmolus-py/     # Python binding
├── python/tmolus/     # Python package と型 stub
├── tests/python/      # Python の test
├── tests/parity/      # 他のツールとの突き合わせの data
├── examples/          # README の例の入力
├── website/           # 文書サイト（Astro Starlight）
└── docs/              # 利用者向けの文書（en/、ja/）、PRD と DD
```

1 session の処理は次の順に流れます。

```mermaid
flowchart LR
    io[読み込みと検証] --> text[正規化と tokenize] --> assign[話者の対応] --> align[alignment] --> report[集計と signature]
```

設計の詳細は [PRD](../prd.html) と [DD](../dd.html) にあります。

## コマンド

Rust（stable）と [uv](https://docs.astral.sh/uv/) を使います。Rust の規約は [.claude/rules/rust.md](../../.claude/rules/rust.md) にあります。

```console
$ cargo fmt --all --check
$ cargo clippy --workspace --all-targets -- -D warnings
$ cargo test --workspace

$ uv sync --no-install-project
$ uv run --no-sync maturin develop --uv
$ uv run --no-sync pytest
$ uv run --no-sync ruff check
$ uv run --no-sync ruff format --check
```

## 文書

利用者向けの文書は英語（`docs/en/`）と日本語（`docs/ja/`）の両方があります。`README.md` と `README.ja.md` も同じです。片方の言語を変えたら、同じ PR でもう片方も直してください。

## 文書サイト

`website/` は `docs/en/`・`docs/ja/` を読み込んで、Astro Starlight のサイトを作ります。main に入ると GitHub Pages に公開されます。手元で見るときは Node.js 22 で次を実行します。

```console
$ cd website
$ npm ci
$ npm run dev
```

トップページは `website/src/content/docs/index.mdx`（英語）と `ja/index.mdx`（日本語）です。それ以外のページは `docs/` から build のたびに生成するので、`docs/` を直してください。
公開するときは、`tools/report_samples.py` が作る HTML レポートの例も `/reports/` に置きます（手元の `npm run dev` には入りません）。

## リリース

`Cargo.toml` の `[workspace.package]` の version と、workspace 依存 `tmolus` の version を上げる PR を main に merge します。
[Release workflow](../../.github/workflows/release.yml) が build と install の確認をしてから `v<version>` の tag を作り、PyPI と crates.io に公開します。tag を手で打つ必要はありません。
build か install の確認で失敗したときは tag を作らないので、修正を main に入れたあと、main で Release workflow を手動実行（workflow_dispatch）すると同じ版で公開をやり直せます。
tag を作った後の公開で失敗したときは、その run の失敗した job を再実行します（公開済みの file と crate は飛ばします）。
tag が誤った commit を指しているときは、tag を消してから main で Release workflow を手動実行（workflow_dispatch）します。tag の ruleset が削除を禁止しているので、tag を消せるのは repo の admin だけです。
版を上げずに Cargo.toml だけを変えた push では公開しません。
