// Draws the installable app's PNG icons (PRD-25) from the Alweice marks in src/assets, into
// public/icons/. The PNGs are committed; run this again only when a mark or a size changes:
//
//   cd web
//   npx playwright install chromium   (once; goes to the user's cache folder)
//   node scripts/make-icons.mjs
//
// It draws each SVG on a page of the icon's size in Playwright's Chromium (already a dev
// dependency) and takes a screenshot, with a transparent background where the icon has none.

import { mkdirSync, readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { chromium } from '@playwright/test'

const here = (path) => new URL(path, import.meta.url)
const color = readFileSync(here('../src/assets/alweice-mark-small.svg'), 'utf8')
const white = readFileSync(here('../src/assets/alweice-mark-white.svg'), 'utf8')
// The default theme's background (monokai's --bg in src/style.css), as in manifest.webmanifest.
const BG = '#272822'

// `scale` is the mark's share of the side; `bg` is null for a transparent background. The
// maskable icon keeps the mark inside the safe zone, and iPhones fill a transparent
// apple-touch-icon with black, so both get the theme's background and a smaller mark.
const icons = [
  { file: 'icon-192.png', size: 192, svg: color, scale: 1, bg: null },
  { file: 'icon-512.png', size: 512, svg: color, scale: 1, bg: null },
  { file: 'icon-maskable-512.png', size: 512, svg: color, scale: 0.7, bg: BG },
  { file: 'apple-touch-icon.png', size: 180, svg: color, scale: 0.7, bg: BG },
  // Android's status bar uses only the alpha: a white mark on nothing.
  { file: 'badge-96.png', size: 96, svg: white, scale: 1, bg: null },
]

const out = here('../public/icons/')
mkdirSync(out, { recursive: true })
const browser = await chromium.launch()
try {
  for (const icon of icons) {
    const page = await browser.newPage({
      viewport: { width: icon.size, height: icon.size },
      deviceScaleFactor: 1,
    })
    const side = Math.round(icon.size * icon.scale)
    await page.setContent(`<!doctype html>
<style>
  html, body { margin: 0; width: 100%; height: 100%; background: ${icon.bg ?? 'transparent'}; }
  body { display: grid; place-items: center; }
  svg { width: ${side}px; height: ${side}px; display: block; }
</style>
${icon.svg}`)
    await page.screenshot({
      path: fileURLToPath(new URL(icon.file, out)),
      type: 'png',
      omitBackground: icon.bg === null,
    })
    await page.close()
    console.log(`public/icons/${icon.file} (${icon.size}x${icon.size})`)
  }
} finally {
  await browser.close()
}
