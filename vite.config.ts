import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { fileURLToPath, URL } from "node:url";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) } },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    proxy: {
      "/api": {
        target: process.env.SPEECH_BEE_API_URL ?? "http://127.0.0.1:3000",
        changeOrigin: true,
      },
    },
    // Rust output and multi-hundred-MB models must not trigger page reloads.
    watch: { ignored: ["**/src-tauri/**", "**/engines/**", "**/models/**", "**/outputs/**", "**/tools/**", "**/.update/**"] },
  },
});
