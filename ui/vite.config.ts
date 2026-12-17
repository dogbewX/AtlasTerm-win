/// <reference types="vitest/config" />
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ["**/crates/**"],
    },
  },
  test: {
    // Keep `?raw` CSS imports intact so tests can read stylesheet sources.
    css: { include: [/\.css\?raw$/] },
  },
});
