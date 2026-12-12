/// <reference types="vitest/config" />
import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import tailwindcss from '@tailwindcss/vite'
import type { Plugin } from 'vite'

/**
 * The libraries an agent's pictures may load (PRD-24 decision 9), copied as they are from the
 * packages to `dist/picture-lib/`, outside the app's bundle; the app never imports them. Each
 * path carries the major version (DESIGN-24 I2): a new major version gets a new path, and the
 * old one stays at least 30 days more, so older pictures keep the version they were drawn with.
 * An update within a major version just replaces the file. Source maps are not shipped.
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
      // This project has no Node types, hence the cast (as in tests/palette.test.ts).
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
    // Fonts always ship as files: the core's CSP (default-src 'self') blocks data: fonts, and Vite
    // would inline the small ones.
    assetsInlineLimit: (file) => (/\.woff2?$/.test(file) ? false : undefined),
  },
  test: {
    environment: 'jsdom',
    include: ['tests/**/*.test.ts'],
  },
})
