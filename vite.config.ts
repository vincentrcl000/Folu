import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";

// Tauri 需要固定端口并禁用自动清理：devUrl 在 tauri.conf.json 里写死了 1420。
export default defineConfig({
  plugins: [vue()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: "127.0.0.1",
  },
  build: {
    // Tauri 用 WebKit（macOS）/ WebView2（Windows），target 按它们支持的语法来。
    target: "safari15",
    outDir: "dist",
    emptyOutDir: true,
  },
});
