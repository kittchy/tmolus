---
paths:
  - "**/*.md"
  - "**/*.html"
  - "**/*.mdx"
---

# 文書の規約

Markdown と HTML を編集するときは、同じ内容を書いた別の言語版や別の文書と食い違いが出ないようにする。

## 編集の前に他の言語版を探す

- 編集する文書に他の言語版があるか確かめる。今ある組は次のとおり

  | 英語 | 日本語 |
  | --- | --- |
  | `README.md` | `README.ja.md` |
  | `docs/en/<名前>.md` | `docs/ja/<名前>.md` |
  | `website/src/content/docs/index.mdx` | `website/src/content/docs/ja/index.mdx` |

- 表に無い文書でも、`<名前>.ja.md` や `en/`・`ja/` の同じ名前の file があれば組とみなす
- 他の言語版があれば、同じ PR で両方を直す。片方だけの PR にしない

## 両方でそろえるもの

- 意味、数値、指標や option の名前、手順の順番
- 見出しの構成（節の数と順番）
- code block と出力例。翻訳せず、そのまま写す
- link の先。言語ごとに対応する文書を指す（英語版から日本語版に飛ばさない。日本語しか無い文書は英語版で `(Japanese)` と添える）

## 言語が 1 つしかない文書

- 上の組に当てはまらない文書は日本語だけで、他の言語版は作らない。`docs/prd.html`、`docs/dd.html`、`tests/parity/` と `tools/`・`fuzz/` の README、`.claude/` 以下がこれに当たる
- これらを変えるときも、同じ事柄を書いた利用者向けの文書（`README.md`・`README.ja.md`、`docs/en/`・`docs/ja/`）と食い違わないかを確かめる。たとえば DD で option の名前や既定値を変えたら、使い方の文書も同じ PR で直す
