import { defineConfig } from "vitest/config";

// Floors are the coverage measured when CI was added: raise them as tests grow, never lower them.
export default defineConfig({
  test: {
    coverage: {
      provider: "v8",
      include: ["src/**/*.js", "scripts/**/*.mjs"],
      reporter: ["text-summary", "lcov"],
      thresholds: { lines: 23, functions: 22, branches: 40, statements: 24 },
    },
  },
});
