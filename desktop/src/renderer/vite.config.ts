import vue from '@vitejs/plugin-vue';
import { join } from 'node:path';
import { defineConfig } from 'vite';

export default defineConfig({
  root: import.meta.dirname,
  // The window loads index.html from a file:// URL
  base: './',
  plugins: [vue()],
  build: {
    outDir: join(import.meta.dirname, '..', '..', 'dist', 'renderer'),
    emptyOutDir: true,
  },
});
