// The rules of a picture's frame (PRD-24 I5): its token, the messages that count, when its page
// navigated away and how its height follows the page; plain functions with a fake clock.
import { describe, expect, it } from 'vitest'
import {
  arrivedAt,
  closesView,
  HeightGovernor,
  MIN_HEIGHT_PX,
  NavigationWatch,
  newToken,
  READY_WAIT_MS,
  readMessage,
} from '../src/components/conversation/picture'

/** A governor with a clock the test moves (`at.now`) and an upper limit it sets (`at.max`). */
function governor(max = 800) {
  const at = { now: 0, max }
  return {
    at,
    g: new HeightGovernor(
      () => at.max,
      () => at.now,
    ),
  }
}

describe('picture frame', () => {
  it('tokens', () => {
    const seen = new Set<string>()
    for (let i = 0; i < 100; i++) {
      const t = newToken()
      expect(t).toMatch(/^[A-Za-z0-9]{32}$/)
      seen.add(t)
    }
    expect(seen.size).toBe(100)
  })

  it('height governor', () => {
    // Kept between 80 and the upper limit (80% of the scrolling area, given by the card).
    const { g, at } = governor(800)
    expect(g.offer(300)).toBe(300)
    expect(g.offer(300)).toBeNull()
    expect(g.offer(10)).toBe(MIN_HEIGHT_PX)
    expect(g.offer(5000)).toBe(800)
    at.max = 600
    expect(g.offer(5000)).toBe(600)
    expect(g.offer(-3)).toBe(80)
    expect(g.offer(300)).toBe(300)
    // An upper limit below the lowest height still gives the lowest.
    at.max = 50
    expect(g.offer(400)).toBe(80)

    // At most 20 a second: from the 21st on only the last is kept, applied when allowed.
    const rate = governor(10_000)
    const applied: (number | null)[] = []
    for (let i = 0; i < 20; i++) {
      rate.at.now = i * 10
      applied.push(rate.g.offer(100 + (i % 2) * 50))
    }
    expect(applied.every((h) => h !== null)).toBe(true)
    rate.at.now = 300
    expect(rate.g.offer(400)).toBeNull()
    expect(rate.g.offer(500)).toBeNull()
    expect(rate.g.offer(450)).toBeNull()
    // The first of the 20 was at 0: the next is allowed at 1000.
    expect(rate.g.due()).toBe(1000)
    rate.at.now = 999
    expect(rate.g.flush()).toBeNull()
    rate.at.now = 1000
    expect(rate.g.flush()).toBe(450)
    expect(rate.g.flush()).toBeNull()
    expect(rate.g.due()).toBeNull()

    // Ten growths in a row by the same amount (±2px): it stays at the height it had.
    const loop = governor(100_000)
    let h = 200
    loop.at.now = 0
    expect(loop.g.offer(h)).toBe(200)
    const grown: (number | null)[] = []
    for (let i = 1; i <= 10; i++) {
      loop.at.now = i * 100
      h += 40 + (i % 3) - 1
      grown.push(loop.g.offer(h))
    }
    // The first nine are applied, the tenth is not.
    expect(grown.slice(0, 9).every((x) => x !== null)).toBe(true)
    expect(grown[9]).toBeNull()
    expect(loop.g.stopped).toBe(true)
    const stoppedAt = grown[8] as number
    loop.at.now = 5000
    expect(loop.g.offer(stoppedAt + 500)).toBeNull()
    // Getting lower is still applied; growing after that is not.
    expect(loop.g.offer(300)).toBe(300)
    expect(loop.g.offer(350)).toBeNull()

    // A growth of another size, or getting lower, starts the count again.
    const broken = governor(100_000)
    h = 200
    broken.g.offer(h)
    for (let i = 1; i <= 30; i++) {
      broken.at.now = i * 100
      h += i % 9 === 0 ? 7 : 40
      expect(broken.g.offer(h)).toBe(h)
    }
    expect(broken.g.stopped).toBe(false)
    const lower = governor(100_000)
    h = 200
    lower.g.offer(h)
    for (let i = 1; i <= 30; i++) {
      lower.at.now = i * 100
      h += i % 9 === 0 ? -5 : 40
      expect(lower.g.offer(h)).toBe(h)
    }
    expect(lower.g.stopped).toBe(false)
  })

  it('picture messages', () => {
    const frame = {}
    const other = {}
    const t = 'A'.repeat(32)
    const from = (data: unknown, source: unknown = frame) => readMessage({ source, data }, frame, t)

    expect(from({ type: 'alweice-picture', ready: t })).toEqual({ kind: 'ready' })
    expect(from({ type: 'alweice-picture', height: 300 })).toEqual({ kind: 'height', value: 300 })
    expect(from({ type: 'alweice-picture', key: 'Escape' })).toEqual({ kind: 'escape' })

    // Another window, another type, another token, a height that is not a finite number.
    expect(from({ type: 'alweice-picture', height: 300 }, other)).toBeNull()
    expect(from({ type: 'alweice-picture', height: 300 }, null)).toBeNull()
    expect(readMessage({ source: null, data: { type: 'alweice-picture', height: 3 } }, null, t)).toBeNull()
    expect(from({ type: 'other', height: 300 })).toBeNull()
    expect(from({ height: 300 })).toBeNull()
    expect(from({ type: 'alweice-picture', ready: 'B'.repeat(32) })).toBeNull()
    expect(from({ type: 'alweice-picture', ready: '' })).toBeNull()
    for (const height of [NaN, Infinity, -Infinity, '300', null, {}]) {
      expect(from({ type: 'alweice-picture', height })).toBeNull()
    }
    expect(from({ type: 'alweice-picture', key: 'Enter' })).toBeNull()
    expect(from({ type: 'alweice-picture' })).toBeNull()
    expect(from('alweice-picture')).toBeNull()
    expect(from(null)).toBeNull()

    // Escape closes the enlarged view only.
    const escape = from({ type: 'alweice-picture', key: 'Escape' })
    expect(closesView(escape, true)).toBe(true)
    expect(closesView(escape, false)).toBe(false)
    expect(closesView(from({ type: 'alweice-picture', height: 3 }), true)).toBe(false)
    expect(closesView(null, true)).toBe(false)
  })

  it('a message comes in at its timeStamp when that is usable', () => {
    // On the performance.now() clock and not after now: when it came in.
    expect(arrivedAt(1100, 1600)).toBe(1100)
    expect(arrivedAt(1600, 1600)).toBe(1600)
    // Anything else: when it is handled, as before.
    expect(arrivedAt(Date.now(), 1600)).toBe(1600)
    expect(arrivedAt(0, 1600)).toBe(1600)
    expect(arrivedAt(-5, 1600)).toBe(1600)
    expect(arrivedAt(Number.NaN, 1600)).toBe(1600)
    expect(arrivedAt(undefined, 1600)).toBe(1600)
  })

  it('navigation is detected', () => {
    expect(READY_WAIT_MS).toBe(300)

    // The ping after the load not answered within 300ms.
    const late = new NavigationWatch()
    late.onLoad(1000)
    expect(late.deadline()).toBe(1300)
    expect(late.check(1299)).toBe('ok')
    expect(late.check(1300)).toBe('navigated')
    expect(late.onReady(1350)).toBe(false)
    expect(late.check(1400)).toBe('navigated')

    // The ping answered within 300ms: not navigated.
    const after = new NavigationWatch()
    after.onLoad(1000)
    expect(after.onReady(1250)).toBe(true)
    expect(after.deadline()).toBeNull()
    expect(after.check(5000)).toBe('ok')

    // A ready before the load does not count: the first page sent it, then navigated before
    // the frame's only load, and the ping after it is not answered.
    const before = new NavigationWatch()
    expect(before.onReady(900)).toBe(false)
    expect(before.check(950)).toBe('ok')
    before.onLoad(1000)
    expect(before.deadline()).toBe(1300)
    expect(before.check(1299)).toBe('ok')
    expect(before.check(1300)).toBe('navigated')

    // A ready before the load and the ping answered after it: not navigated.
    const both = new NavigationWatch()
    both.onReady(900)
    both.onLoad(1000)
    expect(both.onReady(1010)).toBe(true)
    expect(both.check(5000)).toBe('ok')

    // A second load of the same frame, even with every ping answered.
    const twice = new NavigationWatch()
    twice.onLoad(1000)
    twice.onReady(1010)
    expect(twice.check(1100)).toBe('ok')
    twice.onLoad(2000)
    expect(twice.check(2000)).toBe('navigated')
    expect(twice.onReady(2010)).toBe(false)
    expect(twice.check(2100)).toBe('navigated')

    // Nothing loaded yet: nothing to say.
    const none = new NavigationWatch()
    expect(none.deadline()).toBeNull()
    expect(none.check(10_000)).toBe('ok')
  })
})

// What `npm run build` ships for pictures (PRD-24 decision 9): the packages' own files, as they
// are. Skipped before a build (no `dist`). This project has no Node types, hence the cast.
const fs = (await import('node:fs' as string)) as {
  existsSync(path: URL): boolean
  readFileSync(path: URL): Uint8Array
}
// Node's own URL: the test environment's (jsdom) does not resolve `file:` URLs.
const { URL: FileUrl } = (await import('node:url' as string)) as { URL: typeof URL }
const dist = new FileUrl('../dist/', import.meta.url)

describe.skipIf(!fs.existsSync(dist))('picture libraries', () => {
  it('built-in libraries are in dist', () => {
    const libs: [string, string][] = [
      ['picture-lib/mermaid@11/mermaid.min.js', '../node_modules/mermaid/dist/mermaid.min.js'],
      ['picture-lib/chart.js@4/chart.umd.min.js', '../node_modules/chart.js/dist/chart.umd.min.js'],
    ]
    for (const [shipped, from] of libs) {
      const file = new FileUrl(shipped, dist)
      expect(fs.existsSync(file), shipped).toBe(true)
      const a = fs.readFileSync(file)
      const b = fs.readFileSync(new FileUrl(from, import.meta.url))
      expect(a.length, shipped).toBe(b.length)
      expect(
        a.every((byte, i) => byte === b[i]),
        shipped,
      ).toBe(true)
    }
  })
})
