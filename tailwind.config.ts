import type { Config } from "tailwindcss";

// Glyph "Quiet paper" design system. Colour tokens are CSS variables
// (space-separated RGB channels) defined in src/index.css so the same utility
// classes (`bg-bg`, `text-ink`, `border-line`…) flip between light and dark.
const c = (v: string) => `rgb(var(${v}) / <alpha-value>)`;

export default {
  darkMode: "class",
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        bg: c("--c-bg"),
        surface: c("--c-surface"),
        sidebar: c("--c-sidebar"),
        sunken: c("--c-sunken"),
        ink: c("--c-ink"),
        prose: c("--c-prose"),
        muted: c("--c-muted"),
        faint: c("--c-faint"),
        line: c("--c-line"),
        "line-soft": c("--c-line-soft"),
        indigo: c("--c-indigo"),
        "indigo-deep": c("--c-indigo-deep"),
        "indigo-soft": c("--c-indigo-soft"),
        // `accent*` are aliases of the indigo tokens; prefer them in new code.
        accent: c("--c-indigo"),
        "accent-deep": c("--c-indigo-deep"),
        "accent-soft": c("--c-indigo-soft"),
        lime: c("--c-lime"),
        "lime-deep": c("--c-lime-deep"),
        rec: c("--c-rec"),
        "rec-soft": c("--c-rec-soft"),
        green: c("--c-green"),
        "green-soft": c("--c-green-soft"),
        amber: c("--c-amber"),
        "amber-soft": c("--c-amber-soft"),
      },
      borderRadius: {
        // Radius scale: rs 8 (controls) · r 12 (cards) · rl 16 (modals/sheets)
        rs: "8px",
        r: "12px",
        rl: "16px",
      },
      fontFamily: {
        sans: [
          "-apple-system",
          "BlinkMacSystemFont",
          '"SF Pro Text"',
          '"Helvetica Neue"',
          '"Noto Sans Devanagari"',
          "sans-serif",
        ],
        serif: ['"Newsreader Variable"', '"Newsreader"', "Georgia", '"Noto Sans Devanagari"', "serif"],
        dev: ['"Noto Sans Devanagari"', "sans-serif"],
      },
      fontSize: {
        // Type scale. Serif sizes for display/title/heading, sans for the rest.
        display: ["35px", { lineHeight: "1.12", letterSpacing: "-0.015em" }],
        title: ["27px", { lineHeight: "1.2", letterSpacing: "-0.01em" }],
        heading: ["20px", { lineHeight: "1.3", letterSpacing: "-0.005em" }],
        doc: ["17.5px", { lineHeight: "1.7" }],
        body: ["15px", { lineHeight: "1.55" }],
        small: ["13.5px", { lineHeight: "1.45" }],
        micro: ["12px", { lineHeight: "1.35" }],
      },
      boxShadow: {
        card: "var(--shadow-card)",
        pop: "var(--shadow-pop)",
      },
    },
  },
  plugins: [],
} satisfies Config;
