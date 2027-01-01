import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  // The license notices are one large, lazily loaded text chunk.
  build: { target: ["es2022", "safari15"], reportCompressedSize: false, chunkSizeWarningLimit: 800 },
});
