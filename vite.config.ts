import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { resolve } from "path";

// Tauri expects a fixed dev port; multi-page app: fence / settings / onboarding / search
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  resolve: {
    alias: {
      "@": resolve(__dirname, "src"),
    },
  },
  server: {
    port: 5173,
    strictPort: true,
  },
  build: {
    target: "chrome110",
    rollupOptions: {
      input: {
        fence: resolve(__dirname, "fence.html"),
        settings: resolve(__dirname, "settings.html"),
        onboarding: resolve(__dirname, "onboarding.html"),
        search: resolve(__dirname, "search.html"),
      },
    },
  },
});
