import { defineConfig } from 'vite'

// The service worker (src/sw/sw.ts), built after the app into the same dist/ as sw.js: one
// classic script (iife, no import or export), which every browser that does Web Push runs as a
// service worker. `name` is required for iife; nothing reads it. The app's own build already
// emptied dist/ and copied public/, so neither is done again.
export default defineConfig({
  publicDir: false,
  build: {
    emptyOutDir: false,
    lib: {
      entry: 'src/sw/sw.ts',
      formats: ['iife'],
      name: 'alweiceSw',
      fileName: () => 'sw.js',
    },
  },
})
