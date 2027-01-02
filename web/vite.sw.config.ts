import { defineConfig } from 'vite'

// One classic script (iife), which every browser that does Web Push runs as a service worker.
// `name` is required for iife; nothing reads it.
export default defineConfig({
  publicDir: false,
  build: {
    license: { fileName: 'licenses-sw.json' },
    emptyOutDir: false,
    lib: {
      entry: 'src/sw/sw.ts',
      formats: ['iife'],
      name: 'alweiceSw',
      fileName: () => 'sw.js',
    },
  },
})
