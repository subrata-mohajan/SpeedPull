import { defineConfig } from "vitest/config";

// Floors are the coverage measured when CI was added: raise them as tests grow, never lower them.
export default defineConfig({
  test: {
    coverage: {
      provider: "v8",
      include: ["src/**/*.{ts,tsx}"],
      exclude: ["src/main.tsx", "src/vite-env.d.ts", "src/**/*.test.ts"],
      reporter: ["text-summary", "lcov"],
      thresholds: { lines: 10, functions: 12, branches: 12, statements: 14 },
    },
  },
});
