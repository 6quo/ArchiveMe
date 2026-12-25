import { defineConfig } from "vite";

export default defineConfig({
  clearScreen: false,
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**", "**/crates/**"] } },
  // WebView2 is evergreen; fonts stay separate files because the CSP forbids data: URLs.
  build: { target: "chrome123", assetsInlineLimit: 0 },
});
