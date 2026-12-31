import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [tailwindcss(), svelte()],
  clearScreen: false,
  build: {
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (id.includes("@codemirror") || id.includes("@lezer") || id.includes("packages/editor")) {
            if (
              id.includes("mermaid-renderer") ||
              id.includes("math-renderer") ||
              id.includes("lang-rust") ||
              id.includes("lang-python") ||
              id.includes("lang-go") ||
              id.includes("lang-sql") ||
              id.includes("lang-cpp") ||
              id.includes("lang-java") ||
              id.includes("lang-yaml") ||
              id.includes("lang-json") ||
              id.includes("lang-xml") ||
              id.includes("legacy-modes")
            ) {
              return undefined;
            }
            return "editor-core";
          }
          if (id.includes("bits-ui") || id.includes("paneforge") || id.includes("@tanstack")) {
            return "ui-vendor";
          }
        },
      },
    },
  },
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
});
