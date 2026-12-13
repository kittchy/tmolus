# Development

## Architecture

```mermaid
flowchart LR
    py["tmolus (Python)<br/>python/tmolus"] --> bind["tmolus-py<br/>PyO3 binding"]
    cli["tmolus-cli<br/>binary: tmolus"] --> core
    bind --> core["tmolus (crate)<br/>crates/tmolus-core<br/>all computation"]
```

All computation lives in one place, the `tmolus` crate (`crates/tmolus-core`), so Python and the CLI never disagree on numbers.

```text
tmolus/
├── crates/
│   ├── tmolus-core/   # crate name: tmolus. model, io, text, align, assign, metric, report
│   ├── tmolus-cli/    # command line (binary name: tmolus)
│   └── tmolus-py/     # Python binding
├── python/tmolus/     # Python package and type stubs
├── tests/python/      # Python tests
├── tests/parity/      # data for checking against other tools
├── examples/          # inputs for the README examples
├── website/           # documentation site (Astro Starlight)
└── docs/              # user docs (en/, ja/), PRD and DD
```

One session is processed in this order.

```mermaid
flowchart LR
    io[Read and validate] --> text[Normalize and tokenize] --> assign[Map speakers] --> align[Align] --> report[Aggregate and sign]
```

The design is described in the [PRD](../prd.html) and [DD](../dd.html) (Japanese).

## Commands

tmolus uses Rust (stable) and [uv](https://docs.astral.sh/uv/). The Rust conventions are in [.claude/rules/rust.md](../../.claude/rules/rust.md) (Japanese).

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

## Documentation

User docs exist in English (`docs/en/`) and Japanese (`docs/ja/`), as do `README.md` and `README.ja.md`. When you change one language, change the other in the same PR.

## Documentation site

`website/` builds an Astro Starlight site from `docs/en/` and `docs/ja/`. Merging into main publishes it to GitHub Pages. To preview it locally, run the following with Node.js 22.

```console
$ cd website
$ npm ci
$ npm run dev
```

The home pages are `website/src/content/docs/index.mdx` (English) and `ja/index.mdx` (Japanese). The other pages are generated from `docs/` on every build, so edit `docs/` instead.
When publishing, the sample HTML reports made by `tools/report_samples.py` are added under `/reports/` (they are not part of a local `npm run dev`).

## Release

Merge a PR into main that bumps both the `[workspace.package]` version in `Cargo.toml` and the version of the workspace dependency `tmolus`.
The [Release workflow](../../.github/workflows/release.yml) checks the build and install, then creates the `v<version>` tag and publishes to PyPI and crates.io. You do not need to create tags by hand.
If the build or install check fails, no tag is created: after merging a fix into main, run the Release workflow manually on main (workflow_dispatch) to publish the same version.
If publishing fails after the tag is created, re-run the failed jobs of that run (already published files and crates are skipped).
If a tag points to the wrong commit, delete the tag and run the Release workflow manually on main. The tag ruleset forbids deletion, so only repo admins can delete tags.
A push that changes Cargo.toml without bumping the version does not publish.
