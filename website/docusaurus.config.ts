import { themes as prismThemes } from "prism-react-renderer";
import type { Config } from "@docusaurus/types";
import type * as Preset from "@docusaurus/preset-classic";

// This runs in Node.js - Don't use client-side code here (browser APIs, JSX...)

const config: Config = {
  title: "TeamSpeakClaw",
  tagline: "LLM-powered TeamSpeak Bot",
  favicon: "img/favicon.ico",

  // Future flags, see https://docusaurus.io/docs/api/docusaurus-config#future
  future: {
    v4: false, // Improve compatibility with the upcoming Docusaurus v4
  },

  // Set the production url of your site here
  url: "https://tsclaw.dreamhax.cc",
  // Set the /<baseUrl>/ pathname under which your site is served
  // For GitHub pages deployment, it is often '/<projectName>/'
  baseUrl: "/",

  // GitHub pages deployment config.
  // If you aren't using GitHub pages, you don't need these.
  organizationName: "Dr1mH4X", // Usually your GitHub org/user name.
  projectName: "teamspeakclaw-website", // Usually your repo name.

  onBrokenLinks: "throw",

  // Even if you don't use internationalization, you can use this field to set
  // useful metadata like html lang. For example, if your site is Chinese, you
  // may want to replace "en" with "zh-Hans".
  i18n: {
    defaultLocale: "zh-Hans",
    locales: ["zh-Hans", "en"],
    localeConfigs: {
      "zh-Hans": {
        label: "简体中文",
      },
      en: {
        label: "English",
      },
    },
  },
  presets: [
    [
      "classic",
      {
        docs: {
          sidebarPath: "./sidebars.ts",
          // Please change this to your repo.
          // Remove this to remove the "edit this page" links.
          editUrl:
            "https://github.com/Dr1mH4X/TeamSpeakClaw/edit/main/website/",
        },
        theme: {
          customCss: "./src/css/custom.css",
        },
      } satisfies Preset.Options,
    ],
  ],

  themeConfig: {
    // Replace with your project's social card
    image: "img/docusaurus-social-card.jpg",
    colorMode: {
      respectPrefersColorScheme: true,
    },
    navbar: {
      title: "TeamSpeakClaw",
      logo: {
        alt: "TeamSpeakClaw Logo",
        src: "img/logo.svg",
      },
      items: [
        {
          type: "docSidebar",
          sidebarId: "tutorialSidebar",
          position: "left",
          label: "文档",
        },
        {
          to: "/config",
          label: "配置生成",
          position: "left",
        },
        {
          type: "localeDropdown",
          position: "right",
        },
        {
          href: "https://ifdian.net/a/dreamhax",
          label: "赞助",
          position: "right",
        },
        {
          href: "https://github.com/Dr1mH4X/TeamSpeakClaw",
          label: "GitHub",
          position: "right",
        },
      ],
    },
    footer: {
      links: [
        {
          title: "文档",
          items: [
            {
              label: "快速开始",
              to: "/docs/setup",
            },
            {
              label: "配置生成",
              to: "/config",
            },
          ],
        },
        {
          title: "社区",
          items: [
            {
              label: "GitHub Issues",
              href: "https://github.com/Dr1mH4X/TeamSpeakClaw/issues",
            },
            {
              label: "交流群组",
              href: "https://t.me/+6SV537naGlg2NmRl",
            },
          ],
        },
        {
          title: "支持我们",
          items: [
            {
              label: "爱发电",
              href: "https://ifdian.net/a/dreamhax",
            },
          ],
        },
      ],
      copyright: `Copyright © ${new Date().getFullYear()} TeamSpeakClaw. Built with Docusaurus.`,
    },
    prism: {
      theme: prismThemes.github,
      darkTheme: prismThemes.dracula,
    },
  } satisfies Preset.ThemeConfig,
};

export default config;
