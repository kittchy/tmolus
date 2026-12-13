---
name: tmolus-review
description: tmolus の pull request をレビューし、GitHub に日本語でコメントする。「この PR をレビューして」と言われたときに使う。
---

# tmolus の PR レビュー

pull request の差分を読み、下の観点で問題を探して GitHub にコメントする。

## 進め方

1. `gh pr view <番号>` で PR の目的を読む
2. `gh pr diff <番号>` で差分を読む。必要なら周辺のコードも読む
3. 設計書 `docs/prd.html`（要件）と `docs/dd.html`（詳細設計）のうち、差分に関わる箇所を読む
4. Rust の差分があるときは `.claude/rules/rust.md`（Rust の規約）を、Markdown・HTML の差分があるときは `.claude/rules/docs.md`（文書の規約）を読む
5. 下の「レビュー観点」で問題を探す
6. 「コメントの書き方」に従って投稿する

## レビュー観点

### 共通

- バグ・境界値・エラー処理の漏れ
- セキュリティ上の問題
- 性能上の問題（不要なコピー、計算量）
- テストの不足。追加・変更した振る舞いにテストがあるか
- 設計書（`docs/prd.html`, `docs/dd.html`）と食い違っていないか
- `.claude/rules/docs.md` に沿っているか。他の言語版や、同じ事柄を書いた文書と食い違っていないか

### Rust（`crates/`）

- `.claude/rules/rust.md` の規約に沿っているか。lint で止まる項目は CI に任せ、「守らせ方: review」の項目を重点的に見る

### Python（`python/`, `tests/python/`）

- 型ヒントが `.pyi` と一致しているか

## コメントの書き方

- すべて日本語で書く
- 重要度の高い指摘を優先する。細かい好みの指摘は控える
- 特定の行への指摘は `gh api repos/{owner}/{repo}/pulls/<番号>/comments`（`commit_id`・`path`・`line`・`body` を渡す）で書く
- 全体の所感は `gh pr comment` で 1 件だけ書く。問題が無ければその旨を短く書く
- GitHub へのコメントだけを出力とし、レビュー本文をメッセージとして返さない
