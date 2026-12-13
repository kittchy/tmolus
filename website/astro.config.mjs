import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";

export default defineConfig({
  site: "https://kittchy.github.io",
  base: "/tmolus",
  integrations: [
    starlight({
      title: "tmolus",
      logo: {
        light: "./src/assets/tmolus-logo-light.png",
        dark: "./src/assets/tmolus-logo-dark.png",
        replacesTitle: true,
      },
      defaultLocale: "root",
      locales: {
        root: { label: "English", lang: "en" },
        ja: { label: "日本語", lang: "ja" },
      },
      social: [{ icon: "github", label: "GitHub", href: "https://github.com/kittchy/tmolus" }],
      sidebar: [
        {
          label: "Guides",
          translations: { ja: "ガイド" },
          items: ["usage", "scoring", "der", "formats", "comparison", "development"],
        },
      ],
    }),
  ],
});
