import { defineConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';

// The Rust server (docs/api.md) listens on :8080 and serves web/dist with SPA fallback.
// Mock mode: `vite --mode mock` (npm run dev:mock) or VITE_MOCK=1, see src/api/runtime.ts.
export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: {
      '/api': { target: 'http://localhost:8080', changeOrigin: true, ws: true },
    },
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    chunkSizeWarningLimit: 1600,
  },
  test: {
    environment: 'jsdom',
    setupFiles: ['./src/test/setup.ts'],
    css: false,
    restoreMocks: true,
  },
});
