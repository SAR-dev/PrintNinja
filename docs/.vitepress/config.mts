import { fileURLToPath } from "node:url";
import { defineConfig } from "vitepress";
import { withMermaid } from "vitepress-plugin-mermaid";

// Built into the share service's public dir so Vercel and the local
// Fastify server both serve the same static pages.
const outDir = fileURLToPath(new URL("../../server/public/docs", import.meta.url));

// Greyscale-only syntax theme: tokens are told apart by weight and tone,
// never by hue, so code blocks match the black and white design.
const monoTheme = {
  name: "printninja-mono",
  type: "light" as const,
  colors: {
    "editor.background": "#fafafa",
    "editor.foreground": "#171717",
  },
  tokenColors: [
    { scope: ["comment", "punctuation.definition.comment"], settings: { foreground: "#8f8f8f", fontStyle: "italic" } },
    { scope: ["keyword", "storage", "keyword.control", "keyword.operator.new", "constant.language"], settings: { foreground: "#000000", fontStyle: "bold" } },
    { scope: ["string", "string.quoted", "markup.inline.raw"], settings: { foreground: "#6b6b6b" } },
    { scope: ["constant.numeric", "constant.character", "support.constant"], settings: { foreground: "#4d4d4d" } },
    { scope: ["entity.name.function", "support.function", "entity.name.type", "entity.name.class", "support.type", "support.class"], settings: { foreground: "#000000" } },
    { scope: ["variable", "variable.parameter", "meta.object-literal.key", "entity.name.tag", "entity.other.attribute-name"], settings: { foreground: "#171717" } },
    { scope: ["punctuation", "meta.brace", "keyword.operator"], settings: { foreground: "#8f8f8f" } },
    { scope: ["markup.heading", "markup.bold"], settings: { foreground: "#000000", fontStyle: "bold" } },
  ],
};

// The Markdown sources use emoji as section markers. For this black and white
// site they are dropped from rendered prose (headings, lists, bold lead-ins).
// The source files are untouched; code and inline code are never altered.
// Set STRIP_EMOJI to false to bring them back.
const STRIP_EMOJI = true;
const EMOJI = /[\p{Extended_Pictographic}\u{FE0F}\u{200D}\u{20E3}\u{1F3FB}-\u{1F3FF}]+\s*/gu;

function stripEmojiPlugin(md: { core: { ruler: { after: (a: string, b: string, fn: (state: any) => void) => void } } }) {
  md.core.ruler.after("inline", "strip-emoji", (state) => {
    for (const block of state.tokens) {
      if (block.type !== "inline") continue;
      for (const child of block.children ?? []) {
        if (child.type === "text") child.content = child.content.replace(EMOJI, "");
      }
      block.content = block.content.replace(EMOJI, "");
    }
  });
}

const enSidebar = [
  {
    text: "For everyone",
    items: [
      { text: "What's new", link: "/CHANGELOG" },
      { text: "Features", link: "/FEATURES" },
      { text: "Print from your phone", link: "/PRINT_FROM_PHONE" },
      { text: "Troubleshooting", link: "/TROUBLESHOOTING" },
      { text: "Known limitations", link: "/LIMITATIONS" },
      { text: "Glossary", link: "/GLOSSARY" },
      { text: "Test checklist", link: "/TEST_CHECKLIST" },
      { text: "Screenshot gallery", link: "/SCREENSHOT_GALLERY" },
    ],
  },
  {
    text: "For power users",
    items: [
      { text: "Templates and automation", link: "/AUTOMATION" },
      { text: "Environment settings", link: "/ENV" },
      { text: "Self-host the share service", link: "/RELEASE#8-share-the-server-build-docker-image-on-ghcr" },
    ],
  },
  {
    text: "For developers",
    items: [
      {
        text: "Architecture",
        items: [
          { text: "Overview", link: "/ARCHITECTURE" },
          { text: "Rendering and layout", link: "/architecture/RENDERING_AND_LAYOUT" },
          { text: "Printers and transports", link: "/architecture/PRINTERS_AND_TRANSPORTS" },
          { text: "Queue and history", link: "/architecture/QUEUE_AND_HISTORY" },
          { text: "Phone and PC sharing", link: "/architecture/PHONE_AND_PC_SHARING" },
        ],
      },
      { text: "Development", link: "/DEVELOPMENT" },
      { text: "UI guide", link: "/UI_GUIDE" },
      { text: "CI", link: "/CI" },
      { text: "Release", link: "/RELEASE" },
      { text: "Signing", link: "/SIGNING" },
      { text: "Screenshots", link: "/SCREENSHOTS" },
    ],
  },
  { text: "Project", link: "/project-overview" },
];

const jaSidebar = [
  {
    text: "はじめに",
    items: [
      { text: "新機能", link: "/CHANGELOG" },
      { text: "機能一覧", link: "/ja/FEATURES" },
      { text: "スマホから印刷する", link: "/ja/PRINT_FROM_PHONE" },
      { text: "トラブルシューティング", link: "/ja/TROUBLESHOOTING" },
      { text: "制限事項", link: "/ja/LIMITATIONS" },
      { text: "用語集", link: "/ja/GLOSSARY" },
      { text: "テストチェックリスト", link: "/TEST_CHECKLIST" },
      { text: "スクリーンショット", link: "/SCREENSHOT_GALLERY" },
    ],
  },
  {
    text: "上級者向け",
    items: [
      { text: "テンプレートと自動化", link: "/ja/AUTOMATION" },
      { text: "環境設定", link: "/ENV" },
      { text: "共有サービスのセルフホスト", link: "/RELEASE#8-share-the-server-build-docker-image-on-ghcr" },
    ],
  },
  {
    text: "開発者向け",
    items: [
      {
        text: "アーキテクチャ",
        items: [
          { text: "概要", link: "/ja/ARCHITECTURE" },
          { text: "レンダリングとレイアウト", link: "/architecture/RENDERING_AND_LAYOUT" },
          { text: "プリンターと通信方式", link: "/architecture/PRINTERS_AND_TRANSPORTS" },
          { text: "キューと履歴", link: "/architecture/QUEUE_AND_HISTORY" },
          { text: "スマホとPCの連携", link: "/architecture/PHONE_AND_PC_SHARING" },
        ],
      },
      { text: "開発", link: "/DEVELOPMENT" },
      { text: "UIガイド", link: "/UI_GUIDE" },
      { text: "CI", link: "/CI" },
      { text: "リリース", link: "/RELEASE" },
      { text: "署名", link: "/SIGNING" },
    ],
  },
  { text: "プロジェクト概要", link: "/project-overview" },
];

export default withMermaid(
  defineConfig({
    base: "/docs/",
    outDir,
    title: "PrintNinja Docs",
    description: "PrintNinja documentation — English and 日本語",
    appearance: false, // light-only, monochrome design
    lastUpdated: false,
    // Internal backlogs are for the repo, not the public documentation site.
    srcExclude: ["todo/**"],
    head: [
      ["link", { rel: "icon", type: "image/svg+xml", href: "/app-icon.svg" }],
      ["meta", { name: "theme-color", content: "#ffffff" }],
    ],
    markdown: {
      theme: monoTheme,
      config: (md) => {
        if (STRIP_EMOJI) stripEmojiPlugin(md);
        // Phone screenshots are tall; tag them so mono.css can cap their
        // width (the .png paths still read "android-phone" at render time,
        // before Vite swaps them for hashed asset URLs).
        const renderImage =
          md.renderer.rules.image ??
          ((tokens, idx, options, _env, self) =>
            self.renderToken(tokens, idx, options));
        md.renderer.rules.image = (tokens, idx, options, env, self) => {
          const token = tokens[idx];
          if (/\/android-phone\//.test(token.attrGet("src") ?? "")) {
            token.attrJoin("class", "phone-shot");
          }
          return renderImage(tokens, idx, options, env, self);
        };
      },
    },
    themeConfig: {
      logo: "/app-icon.svg",
      siteTitle: "PrintNinja",
    },
    mermaid: {
      theme: "base",
      // SVG text labels: HTML labels were measured in one font and drawn in
      // another, which clipped the second line of long node labels.
      htmlLabels: false,
      flowchart: { htmlLabels: false, useMaxWidth: true, padding: 12 },
      themeVariables: {
        background: "#ffffff",
        primaryColor: "#ffffff",
        primaryTextColor: "#111111",
        primaryBorderColor: "#111111",
        lineColor: "#6b6b6b",
        secondaryColor: "#f2f2f2",
        tertiaryColor: "#fafafa",
        fontFamily: 'Inter, -apple-system, BlinkMacSystemFont, "Segoe UI", "Hiragino Sans", "Noto Sans JP", sans-serif',
        fontSize: "14px",
      },
    },
    locales: {
      root: {
        label: "English",
        lang: "en",
        themeConfig: {
          nav: [{ text: "PrintNinja", link: "/" }],
          sidebar: enSidebar,
          outline: "Deep",
          search: { provider: "local" },
          editLink: false,
          footer: { message: "PrintNinja — silent printing", copyright: "© 2026" },
        },
      },
      ja: {
        label: "日本語",
        lang: "ja",
        themeConfig: {
          nav: [{ text: "PrintNinja", link: "/" }],
          sidebar: jaSidebar,
          outline: "Deep",
          search: { provider: "local", options: { translations: { button: { buttonText: "検索" } } } },
          editLink: false,
          footer: { message: "PrintNinja — 静かな印刷", copyright: "© 2026" },
        },
      },
    },
  }),
);
