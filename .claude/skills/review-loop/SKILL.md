---
name: review-loop
description: 自分の PR に Claude PR Review（GitHub Actions）の指摘が付かなくなるまで、指摘の修正・commit・push・レビュー待ちを繰り返す。「レビューが通るまで直して」「指摘がなくなるまで回して」と言われたときに使う。
---

# 自動レビューの指摘がなくなるまで直す

`.github/workflows/claude-review.yml` が PR に付けるレビューを読み、指摘を直して push する。これを最大 5 周くり返す。
レビューを書くのは tmolus-review skill で、全体コメントの最後の行に `判定: 指摘なし` か `判定: 指摘あり（N 件）` を書く。

## 始める前に

- 対象の PR 番号を確かめる。指定がなければ、今の branch の PR を使う
- 作業ツリーに未 commit の変更がないことを確かめる
- PR が Draft でないことを確かめる。Draft の PR ではレビューが動かないので、止めてユーザーに Ready for review にしてよいか聞く

## 1 周の手順

1. **レビューの run を待つ**
   - `git rev-parse HEAD` で、push 済みの最新 commit の SHA を取る
   - `gh run list --workflow claude-review.yml --commit <SHA> --json databaseId,status,conclusion` で run を探す。まだ無ければ 30 秒おいて探し直す
   - `gh run watch <run id> --exit-status` で終わるまで待つ
2. **判定を読む**
   - `gh api repos/{owner}/{repo}/issues/<PR>/comments` から、`claude[bot]` が最後に書いた全体コメントを取る
   - そのコメントが今回の run より前のものなら、レビューが skip されている。止めて報告する（workflow file が main と違うと skip される）
   - 最後の行が `判定: 指摘なし` なら終わる
3. **指摘を集める**
   - `gh api repos/{owner}/{repo}/pulls/<PR>/comments` から、`user.login` が `claude[bot]` で、`commit_id` が今回の SHA の行コメントを取る
   - 全体コメントに書かれた指摘も拾う
4. **直す**
   - 指摘ごとに直す。直したら、lint・format・test を実行する（コマンドは docs/ja/development.md を見る）
   - 次のどれかに当たる指摘は直さない。その周の終わりに止めて、ユーザーに相談する
     - 設計書（`docs/prd.html`, `docs/dd.html`）と食い違う
     - 好みが分かれる、または設計の変更が要る
     - 前の周で直した箇所を元に戻す
5. **commit・push して返信する**
   - 指摘ごとに、意味のまとまりで commit する
   - push する
   - 各行コメントに `gh api repos/{owner}/{repo}/pulls/<PR>/comments/<comment id>/replies -f body=...` で返信する。本文の先頭に【AI 返信】を付け、どの commit で何を直したか、または直さなかった理由を書く
6. 1 に戻る

## 止める条件

- `判定: 指摘なし` になった
- 5 周終えた。残った指摘を報告する
- 手順 4 で相談が要る指摘があった
- レビューの run が失敗した、または skip された（PR が途中で Draft に戻された場合も含む）
- test が通らず、自分では直せない

## 最後の報告

周回数、直した指摘、残った指摘とその理由を短くまとめて返す。
