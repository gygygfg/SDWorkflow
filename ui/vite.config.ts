import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

const backend = process.env.SDW_PROXY_TARGET ?? 'http://127.0.0.1:18765';

export default defineConfig({
  plugins: [react()],
  base: './',
  define: {
    __UI_BUILD__: JSON.stringify('v2-r1'),
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    chunkSizeWarningLimit: 900,
    rollupOptions: {
      output: {
        manualChunks: {
          react: ['react', 'react-dom'],
          query: ['@tanstack/react-query'],
          three: ['three'],
        },
      },
    },
  },
  server: {
    host: '127.0.0.1',
    port: 5173,
    strictPort: true,
    proxy: {
      '/api': backend,
      '/health': backend,
    },
  },
});
