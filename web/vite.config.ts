import { defineConfig } from 'vitest/config';
import { loadEnv } from 'vite';
import react from '@vitejs/plugin-react';

// Environment: web/env.example. Only VITE_* variables are bundled into the browser code;
// API_PROXY_TARGET has no VITE_ prefix, so it is read here for the dev server only.
// The Rust server (docs/config.md) listens on :8080 and also serves web/dist itself.
export default defineConfig(({ mode }) => {
  const env = loadEnv(mode, process.cwd(), '');
  const apiTarget = env.API_PROXY_TARGET || 'http://localhost:8080';
  return {
    plugins: [react()],
    server: {
      port: 5173,
      proxy: {
        // HTTP and the /api/ws WebSocket.
        '/api': { target: apiTarget, changeOrigin: true, ws: true },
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
      unstubGlobals: true,
    },
  };
});
