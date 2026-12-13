# tmolus

会議音声の書き起こし（誰が・いつ・何を言ったか）を評価する OSS。計算は Rust の core にあり、CLI と Python から使う。

## 設計

- 要件は `docs/prd.html`、詳細設計は `docs/dd.html` にある。作業の前に関わる章を読む
- 仕様（入出力の形式、API、Error の種類など）を変えたら、DD も同じ PR で直す

## 構成

| directory | 中身 |
| --- | --- |
| `crates/tmolus-core` | 計算のすべて。crate 名は `tmolus`（`use tmolus::…`） |
| `crates/tmolus-cli` | CLI。crate 名は `tmolus-cli`、binary 名は `tmolus` |
| `crates/tmolus-py` | PyO3 の binding |
| `python/tmolus` | Python package と型 stub（`_tmolus.pyi`） |
| `tests/python` | Python の test |
| `tests/parity` | 他のツールとの突き合わせの data |
| `website` | 文書サイト（Astro Starlight）。`docs/` を build 時に読み込み、GitHub Pages に公開する |
| `tools` | 評価データの取得、推論、突き合わせ data の生成の script |

## 開発コマンドとリリース

[docs/ja/development.md](docs/ja/development.md) を読む。CI と同じ fmt・clippy・test・ruff・pytest の command と、リリースの手順が書いてある。

- リリースは版上げ PR を merge するだけで、tag は CI が作る。tag を手で打たない

## 守ること

- 文書の規約は [.claude/rules/docs.md](.claude/rules/docs.md)。利用者向けの文書は英語と日本語の 2 つあり、片方を変えたら同じ PR でもう片方も直す
- Rust の規約は [.claude/rules/rust.md](.claude/rules/rust.md)。panic しない、CLI と Python で同じ処理は core に置く、などが入っている
- 突き合わせの data（`tests/parity/`）は `tools/gen_parity.py` で作る。相手ツールの版は script 先頭の PEP 723 inline metadata で固定する。この script は CI では回さない
- `tools/` の script の依存は tmolus 本体の依存に入れない

## GitHub

- PR 本文に `Closes #N` を書く。本文は短くする（要点・Closes・確認方法）
- CI の job 名（`.github/workflows/ci.yml` の `name:`）を変えるときは、必須チェックを決めている kittchy/infrastructure の `rulesets.tf` も直す
- PR のレビューは Claude PR Review workflow が [tmolus-review](.claude/skills/tmolus-review/SKILL.md) skill で行う。指摘への対応を回すときは [review-loop](.claude/skills/review-loop/SKILL.md) skill を使う
