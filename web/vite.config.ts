import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  build: {
    rollupOptions: {
      /** The console, the menu bar panel, and the windows for software updates and code changes. */
      input: ["index.html", "tray.html", "update.html", "changes.html"],
      output: {
        manualChunks(id) {
          if (!id.includes("node_modules")) return undefined;
          if (id.includes("/react/") || id.includes("/react-dom/") || id.includes("/scheduler/")) return "react-vendor";
          if (id.includes("/radix-ui/") || id.includes("/@radix-ui/")) return "radix-vendor";
          if (id.includes("/motion/") || id.includes("/framer-motion/")) return "motion-vendor";
          if (id.includes("/lucide-react/")) return "icons-vendor";
          return undefined;
        },
      },
    },
  },
  server: {
    host: "127.0.0.1",
    port: 5173,
    proxy: {
      "/api": {
        target: "http://127.0.0.1:3721",
        changeOrigin: true,
      },
    },
  },
});
