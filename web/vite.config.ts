import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

// `mise run web-dev` proxies /api to a running `rustoscope serve --port N`.
// changeOrigin rewrites Host to 127.0.0.1:N so the server's Host check passes.
const port = process.env.RUSTOSCOPE_PORT ?? "7878";

export default defineConfig({
  plugins: [svelte()],
  server: {
    proxy: {
      "/api": { target: `http://127.0.0.1:${port}`, changeOrigin: true },
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    reportCompressedSize: true,
    // The CodeMirror chunk (~510 kB) is loaded lazily when the code panel opens.
    chunkSizeWarningLimit: 600,
  },
  worker: { format: "es" },
});
