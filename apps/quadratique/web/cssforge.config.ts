import { defineConfig } from "@hebilicious/cssforge";

const theme = (palette: Record<string, string>, settings?: { atRule: string }) => ({
  value: {
    ui: {
      value: {
        surface: "var(--surface)",
        raised: "var(--raised)",
        sunken: "var(--sunken)",
        line: "var(--line)",
        ink: "var(--ink)",
        muted: "var(--muted)",
        faint: "var(--faint)",
        accent: "var(--accent)",
        backlog: "var(--backlog)",
        unstarted: "var(--unstarted)",
        started: "var(--started)",
        completed: "var(--completed)",
        canceled: "var(--canceled)",
        urgent: "var(--urgent)",
      },
      variables: palette,
      settings: { variantNameOnly: true },
    },
  },
  ...(settings === undefined ? {} : { settings }),
});

export default defineConfig({
  colors: {
    palette: {
      value: {
        stone: {
          value: {
            0: { hex: "#ffffff" },
            50: { hex: "#f6f7fa" },
            100: { hex: "#eaedf3" },
            200: { hex: "#dce0e9" },
            400: { hex: "#949eb4" },
            500: { hex: "#5c657a" },
            700: { hex: "#343946" },
            800: { hex: "#2c3140" },
            850: { hex: "#232735" },
            900: { hex: "#191d2a" },
            950: { hex: "#12151f" },
            1000: { hex: "#edf0fa" },
          },
        },
        indigo: { value: { 400: { hex: "#acacff" }, 600: { hex: "#5346cf" } } },
        amber: { value: { 400: { hex: "#f6bf60" }, 600: { hex: "#ba7307" } } },
        green: { value: { 400: { hex: "#57d7a1" }, 600: { hex: "#118559" } } },
        red: { value: { 400: { hex: "#ff897f" }, 600: { hex: "#c7353d" } } },
      },
    },
    theme: {
      light: theme({
        surface: "palette.stone.0",
        raised: "palette.stone.50",
        sunken: "palette.stone.100",
        line: "palette.stone.200",
        ink: "palette.stone.900",
        muted: "palette.stone.500",
        faint: "palette.stone.400",
        accent: "palette.indigo.600",
        backlog: "palette.stone.400",
        unstarted: "palette.stone.500",
        started: "palette.amber.600",
        completed: "palette.green.600",
        canceled: "palette.stone.400",
        urgent: "palette.red.600",
      }),
      dark: theme(
        {
          surface: "palette.stone.900",
          raised: "palette.stone.950",
          sunken: "palette.stone.850",
          line: "palette.stone.700",
          ink: "palette.stone.1000",
          muted: "palette.stone.400",
          faint: "palette.stone.500",
          accent: "palette.indigo.400",
          backlog: "palette.stone.500",
          unstarted: "palette.stone.400",
          started: "palette.amber.400",
          completed: "palette.green.400",
          canceled: "palette.stone.500",
          urgent: "palette.red.400",
        },
        { atRule: "@media (prefers-color-scheme: dark)" },
      ),
    },
  },
  primitives: {
    font: {
      value: {
        family: {
          value: {
            body: 'Inter, ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif',
            mono: 'ui-monospace, SFMono-Regular, "JetBrains Mono", Menlo, Consolas, monospace',
          },
        },
        size: { value: { small: "12px", body: "14px", title: "16px" } },
      },
    },
    corner: { value: { radius: { value: { small: "6px", large: "10px" } } } },
  },
  spacing: {
    custom: {
      size: {
        value: {
          1: "0.25rem",
          2: "0.5rem",
          3: "0.75rem",
          4: "1rem",
          6: "1.5rem",
          8: "2rem",
        },
      },
    },
  },
});
