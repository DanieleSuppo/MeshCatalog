import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

export default defineConfig(({ command }) => ({
  clearScreen: false,
  plugins: [react()],
  // Production assets must not pick up local dotenv or VITE_* process values.
  envDir: command === 'build' ? false : undefined,
  envPrefix: command === 'build' ? [] : undefined,
  // Use Three's ESM sources so Rollup can split the lazy viewport without raising the size budget.
  resolve: command === 'build' ? { alias: [{ find: /^three$/, replacement: 'three/src/Three.js' }] } : undefined,
  build: {
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (!id.includes('/node_modules/three/src/')) return;
          if (/\/src\/(materials|objects|geometries|lights|cameras|scenes)\//.test(id)) return 'three-core';
          if (id.endsWith('/Three.js')) return 'three';
        },
      },
    },
  },
  server: {
    host: '127.0.0.1',
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ['**/src-tauri/**'],
    },
  },
}));
