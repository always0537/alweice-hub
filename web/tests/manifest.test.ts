// What makes the Hub installable as an app (PRD-25): the manifest, its icons and the links in
// index.html. Read from the disk (this project has no Node types, hence the cast).
import { describe, expect, it } from 'vitest'

const fs = (await import('node:fs' as string)) as {
  readFileSync(path: URL): Uint8Array
  readFileSync(path: URL, encoding: 'utf8'): string
  existsSync(path: URL): boolean
}
// Not `new URL(…, import.meta.url)` itself: Vite would turn that into an asset URL.
const here = import.meta.url
const publicFile = (path: string) => new URL(`../public${path}`, here)

type Icon = { src: string; sizes: string; type: string; purpose?: string }

/** A PNG's width and height, from its IHDR chunk (bytes 16 to 23, big-endian). */
function pngSize(path: URL): [number, number] {
  const bytes = fs.readFileSync(path)
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  expect([...bytes.slice(1, 4)].map((b) => String.fromCharCode(b)).join('')).toBe('PNG')
  return [view.getUint32(16), view.getUint32(20)]
}

describe('installable app', () => {
  it('the manifest says what PRD-25 says', () => {
    const manifest = JSON.parse(fs.readFileSync(publicFile('/manifest.webmanifest'), 'utf8'))
    expect(manifest.name).toBe('Alweice Hub')
    expect(manifest.short_name).toBe('Alweice Hub')
    expect(manifest.start_url).toBe('/')
    expect(manifest.scope).toBe('/')
    expect(manifest.display).toBe('standalone')
    expect(manifest.theme_color).toBe('#272822')
    expect(manifest.background_color).toBe('#272822')
    const icons = manifest.icons as Icon[]
    const has = (sizes: string, purpose: string) =>
      icons.some((i) => i.sizes === sizes && (i.purpose ?? 'any') === purpose)
    expect(has('192x192', 'any')).toBe(true)
    expect(has('512x512', 'any')).toBe(true)
    expect(has('512x512', 'maskable')).toBe(true)
    for (const icon of icons) {
      expect(icon.type).toBe('image/png')
      expect(fs.existsSync(publicFile(icon.src)), icon.src).toBe(true)
      const side = Number(icon.sizes.split('x')[0])
      expect(pngSize(publicFile(icon.src))).toEqual([side, side])
    }
  })

  it('icons exist at their sizes', () => {
    const sizes: Record<string, number> = {
      'icon-192.png': 192,
      'icon-512.png': 512,
      'icon-maskable-512.png': 512,
      'apple-touch-icon.png': 180,
      'badge-96.png': 96,
    }
    for (const [file, side] of Object.entries(sizes)) {
      expect(pngSize(publicFile(`/icons/${file}`)), file).toEqual([side, side])
    }
  })

  it('index.html links the manifest', () => {
    const html = fs.readFileSync(new URL('../index.html', here), 'utf8')
    expect(html).toContain('<link rel="manifest" href="/manifest.webmanifest" />')
    expect(html).toContain('<meta name="theme-color" content="#272822" />')
    expect(html).toContain('<link rel="apple-touch-icon" href="/icons/apple-touch-icon.png" />')
  })
})
