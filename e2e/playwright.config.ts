/**
 * Playwright Test over CDP to the e2e build of Cutframe (design `e2e-testing.md`, task 0490).
 * Run it with `pnpm e2e` from the repo root: that builds the app first. One app instance serves
 * every spec, so specs run one at a time in file order.
 */
import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./specs",
  globalSetup: "./src/global-setup.ts",
  outputDir: "./results/artifacts",
  workers: 1,
  fullyParallel: false,
  retries: 0,
  timeout: 120_000,
  expect: { timeout: 15_000 },
  reporter: [
    ["list"],
    ["json", { outputFile: "./results/report.json" }],
    ["html", { outputFolder: "./results/html", open: "never" }],
  ],
  use: { actionTimeout: 15_000 },
});
