import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// O servidor Rust (porta 3000) serve o HTML; o Vite serve os módulos em desenvolvimento e,
// no build, grava os assets e o manifest em ../public/build (frontend.build_dir).
export default defineConfig(({ command }) => ({
  base: command === "build" ? "/build/" : "/",
  plugins: [react(), tailwindcss()],
  // Os mesmos atalhos do tsconfig.json: `@rors/react` é o código em src/rors/.
  resolve: {
    alias: [
      { find: "@rors/react", replacement: "/src/rors/index.ts" },
      { find: /^@\//, replacement: "/src/" },
    ],
  },
  server: {
    port: 5173,
    strictPort: true,
    origin: "http://localhost:5173",
    cors: { origin: "http://localhost:3000" },
  },
  build: {
    outDir: "../public/build",
    emptyOutDir: true,
    manifest: true,
    rollupOptions: { input: "src/main.tsx" },
  },
}));
