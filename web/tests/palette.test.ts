// Tailwind's built-in palette and shadows are off (PRD-07): every color comes from the themes in
// style.css. A class like slate-500 or bg-white would quietly draw nothing, so none may be left.
import { describe, expect, it } from 'vitest'

// Every .vue, .ts and .css file under src, by its path from here. The test runner blanks CSS
// imports, so their text is read from the disk (this project has no Node types, hence the cast).
const found = import.meta.glob<string>('../src/**/*.{vue,ts,css}', {
  query: '?raw',
  import: 'default',
  eager: true,
})
const fs = (await import('node:fs' as string)) as {
  readFileSync(path: URL, encoding: 'utf8'): string
}
const files: Record<string, string> = Object.fromEntries(
  Object.entries(found).map(([path, text]) => [
    path,
    path.endsWith('.css') ? fs.readFileSync(new URL(path, import.meta.url), 'utf8') : text,
  ]),
)

const UTILITY =
  'bg|text|border|ring|outline|fill|stroke|from|to|via|divide|placeholder|accent|caret|decoration|shadow'
const PALETTE =
  'slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose'
// Variants and the side forms (border-t-, ring-offset-…) included: whatever precedes the name.
const BUILT_IN = new RegExp(
  `(?<![\\w-])(?:[\\w:\\[\\]&>*-]*:)?(?:${UTILITY})(?:-[a-z]+)?-(?:(?:${PALETTE})-\\d{2,3}|white\\b|black\\b)`,
  'g',
)

describe('the palette', () => {
  it('no built-in palette is left', () => {
    expect(Object.keys(files).length).toBeGreaterThan(40)
    const hits = Object.entries(files).flatMap(([file, text]) =>
      [...text.matchAll(BUILT_IN)].map((m) => `${file}: ${m[0]}`),
    )
    expect(hits).toEqual([])

    const css = files['../src/style.css']!
    const theme = /@theme\s*\{([\s\S]*?)\r?\n\}/.exec(css)![1]!
    expect(theme).toMatch(/^\s*--color-\*: initial;\r?$/m)
    expect(theme).toMatch(/^\s*--shadow-\*: initial;\r?$/m)
  })

  it('inline code colors are readable on both backgrounds', () => {
    const css = files['../src/style.css']!
    const block = (start: string) => {
      const from = css.indexOf(start)
      expect(from, start).toBeGreaterThanOrEqual(0)
      const end = /^\}\r?$/m.exec(css.slice(from))
      expect(end, start).not.toBeNull()
      return css.slice(from, from + end!.index)
    }
    const read = (theme: string, name: string) => {
      const value = new RegExp(`^\\s*${name}:\\s*([^;]+);`, 'm').exec(theme)?.[1]
      expect(value, name).toBeDefined()
      return value!
    }
    const hex = (value: string) => {
      const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(value)
      expect(m, value).not.toBeNull()
      return [m![1]!, m![2]!, m![3]!].map((c) => parseInt(c, 16))
    }
    const rgba = (value: string) => {
      const m = /^rgba\(\s*(\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\s*\)$/.exec(value)
      expect(m, value).not.toBeNull()
      return { rgb: [m![1]!, m![2]!, m![3]!].map(Number), alpha: Number(m![4]) }
    }
    const luminance = (rgb: number[]) => {
      const [r, g, b] = rgb.map((c) => {
        const s = c / 255
        return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4
      })
      return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!
    }
    const contrast = (a: number[], b: number[]) => {
      const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x)
      return (hi! + 0.05) / (lo! + 0.05)
    }

    const themes = {
      monokai: { block: block(':root,'), ink: '#c4a5ff', tint: 'rgba(174, 129, 255, 0.14)' },
      light: {
        block: block("[data-theme='light'] {"),
        ink: '#7c3aed',
        tint: 'rgba(124, 58, 237, 0.08)',
      },
    }
    for (const [name, theme] of Object.entries(themes)) {
      expect(read(theme.block, '--code-inline'), name).toBe(theme.ink)
      expect(read(theme.block, '--code-inline-bg'), name).toBe(theme.tint)
    }
    for (const [name, theme] of Object.entries(themes)) {
      const ink = hex(read(theme.block, '--code-inline'))
      const tint = rgba(read(theme.block, '--code-inline-bg'))
      for (const base of ['--bg', '--surface']) {
        const under = hex(read(theme.block, base))
        const mixed = under.map((c, i) => tint.alpha * tint.rgb[i]! + (1 - tint.alpha) * c)
        expect(contrast(ink, mixed), `${name} on ${base}`).toBeGreaterThanOrEqual(4.5)
      }
    }
  })

  it('catches what it should, and only that', () => {
    const hits = (text: string) => [...text.matchAll(BUILT_IN)].map((m) => m[0])
    expect(hits('class="bg-slate-100 hover:text-red-700 border-t-amber-300 shadow-black"')).toEqual([
      'bg-slate-100',
      'hover:text-red-700',
      'border-t-amber-300',
      'shadow-black',
    ])
    expect(hits('bg-white text-white ring-emerald-500/40')).toEqual([
      'bg-white',
      'text-white',
      'ring-emerald-500',
    ])
    // The themes' own names are fine.
    expect(
      hits('bg-accent-tint text-waiting-ink border-line-strong shadow-sm shadow-md text-fg-2'),
    ).toEqual([])
  })
})
