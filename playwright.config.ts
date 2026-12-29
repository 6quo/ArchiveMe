import { defineConfig } from "@playwright/test";

/**
 * - `ui`: the interface alone, in Edge (the engine WebView2 embeds), against a
 *   scripted backend. Covers states that are hard to provoke for real.
 * - `app`: the actual ArchiveMe.exe and its Rust backend, driven through
 *   WebView2's debugging port, on a throwaway user profile.
 */
export default defineConfig({
  forbidOnly: !!process.env["CI"],
  reporter: [["list"]],
  use: { locale: "fr-FR", trace: "retain-on-failure" },
  projects: [
    {
      name: "ui",
      testDir: "tests/ui",
      fullyParallel: true,
      use: { channel: "msedge", baseURL: "http://localhost:1420", viewport: { width: 1120, height: 800 } },
    },
    // No traces: recording one fails when the application itself exits.
    { name: "app", testDir: "tests/app", workers: 1, timeout: 60_000, use: { trace: "off" } },
  ],
  webServer: {
    command: "npm run dev",
    url: "http://localhost:1420",
    reuseExistingServer: !process.env["CI"],
  },
});
