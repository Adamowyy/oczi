import { defineConfig } from "vite";
import { resolve } from "node:path";

export default defineConfig({
  clearScreen: false,
  server: { port: 1420, strictPort: true, host: "127.0.0.1" },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    target: "chrome110",
    minify: "esbuild",
    sourcemap: false,
    emptyOutDir: true,
    rollupOptions: {
      input: {
        island: resolve(__dirname, "index.html"),
        settings: resolve(__dirname, "settings.html"),
        // own page and styles, island CSS cannot leak in
        snip: resolve(__dirname, "snip.html"),
        // pinned crop: own window, same isolation as snip
        pin: resolve(__dirname, "pin.html"),
        // one page per PC window
        health: resolve(__dirname, "health.html"),
        debloat: resolve(__dirname, "debloat.html"),
      },
    },
  },
});
