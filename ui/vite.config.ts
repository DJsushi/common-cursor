import vue from "@vitejs/plugin-vue";
import { defineConfig } from "vitest/config";

// Tauri's dev window loads this fixed port (`devUrl` in src-tauri/tauri.conf.json).
export default defineConfig({
  plugins: [vue()],
  clearScreen: false,
  server: { port: 5173, strictPort: true },
  test: { include: ["src/**/*.test.ts"] },
});
