// docs/ の Markdown をサイトの content に写す。docs/ を正本とし、ここで生成した file は commit しない。
import { copyFileSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const site = join(dirname(fileURLToPath(import.meta.url)), "..");
const repo = join(site, "..");
const base = "/tmolus/";
const blob = "https://github.com/kittchy/tmolus/blob/main/";

// 言語ごとの出力先。英語は root（URL に言語を付けない）
const locales = { en: "", ja: "ja/" };

function rewriteLinks(body, prefix) {
  return body.replace(/\]\(([^)\s]+)\)/g, (match, target) => {
    if (/^[a-z]+:|^#/.test(target)) return match;
    if (target.startsWith("../../")) return `](${blob}${target.slice(6)})`;
    if (target.startsWith("../")) return `](${base}${target.slice(3)})`;
    const m = target.match(/^([\w-]+)\.md(#.*)?$/);
    if (m) return `](${base}${prefix}${m[1]}/${m[2] ?? ""})`;
    return match;
  });
}

for (const [lang, prefix] of Object.entries(locales)) {
  const src = join(repo, "docs", lang);
  const out = join(site, "src/content/docs", prefix);
  mkdirSync(out, { recursive: true });
  for (const file of readdirSync(out)) {
    if (file.endsWith(".md")) rmSync(join(out, file));
  }
  for (const file of readdirSync(src).filter((f) => f.endsWith(".md"))) {
    const name = file.replace(/\.md$/, "");
    const text = readFileSync(join(src, file), "utf8");
    const heading = text.match(/^# (.+)\n/);
    if (!heading) throw new Error(`docs/${lang}/${file} の先頭に # の見出しがありません`);
    const body = rewriteLinks(text.slice(heading[0].length), prefix);
    const front = [
      "---",
      `title: ${JSON.stringify(heading[1])}`,
      `editUrl: ${JSON.stringify(`${blob.replace("/blob/", "/edit/")}docs/${lang}/${file}`)}`,
      "---",
    ].join("\n");
    writeFileSync(join(out, file), `${front}\n${body}`);
  }
}

// 設計書とロゴは docs/ にある実物を写す
mkdirSync(join(site, "public"), { recursive: true });
for (const file of ["prd.html", "dd.html"]) {
  copyFileSync(join(repo, "docs", file), join(site, "public", file));
}
mkdirSync(join(site, "src/assets"), { recursive: true });
for (const file of ["tmolus-logo-light.png", "tmolus-logo-dark.png"]) {
  copyFileSync(join(repo, "docs/assets", file), join(site, "src/assets", file));
}
