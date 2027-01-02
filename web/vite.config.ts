/// <reference types="vitest/config" />
import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import tailwindcss from '@tailwindcss/vite'
import type { Plugin } from 'vite'

/**
 * Older pictures load these paths: a new major version gets a new path, and the old one stays at
 * least 30 days more.
 */
const pictureLibs: Record<string, string> = {
  'picture-lib/mermaid@11/mermaid.min.js': './node_modules/mermaid/dist/mermaid.min.js',
  'picture-lib/chart.js@4/chart.umd.min.js': './node_modules/chart.js/dist/chart.umd.min.js',
}

function pictureLibPlugin(): Plugin {
  return {
    name: 'alweice-picture-lib',
    apply: 'build',
    async generateBundle() {
      const fs = (await import('node:fs' as string)) as { readFileSync(path: URL): Uint8Array }
      for (const [fileName, from] of Object.entries(pictureLibs)) {
        const source = fs.readFileSync(new URL(from, import.meta.url))
        this.emitFile({ type: 'asset', fileName, source })
      }
    },
  }
}

export default defineConfig({
  plugins: [vue(), tailwindcss(), pictureLibPlugin()],
  build: {
    license: { fileName: 'licenses-app.json' },
    // The core's CSP (default-src 'self') blocks data: fonts, and Vite would inline the small ones.
    assetsInlineLimit: (file) => (/\.woff2?$/.test(file) ? false : undefined),
  },
  test: {
    environment: 'jsdom',
    include: ['tests/**/*.test.ts'],
  },
})
