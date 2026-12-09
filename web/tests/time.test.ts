import { describe, expect, it } from 'vitest'
import { ago } from '../src/time'

// Local times: "today" and "yesterday" follow the browser's time zone.
const at = (y: number, m: number, d: number, h: number, min: number, s = 0) =>
  new Date(y, m - 1, d, h, min, s).getTime()
const secs = (ms: number) => ms / 1000

describe('time', () => {
  it('relative times', () => {
    const now = at(2026, 12, 10, 15, 0)
    expect(ago(secs(now - 30_000), now)).toBe('just now')
    expect(ago(secs(now), now)).toBe('just now')
    // A clock a little ahead of the core's: still just now.
    expect(ago(secs(now + 5_000), now)).toBe('just now')
    expect(ago(secs(now - 60_000), now)).toBe('1m ago')
    expect(ago(secs(now - 5 * 60_000), now)).toBe('5m ago')
    expect(ago(secs(now - 59 * 60_000), now)).toBe('59m ago')
    expect(ago(secs(at(2026, 12, 10, 12, 0)), now)).toBe('3h ago')
    expect(ago(secs(at(2026, 12, 10, 0, 1)), now)).toBe('14h ago')
    expect(ago(secs(at(2026, 12, 9, 23, 59)), now)).toBe('yesterday')
    expect(ago(secs(at(2026, 12, 9, 0, 0)), now)).toBe('yesterday')
    expect(ago(secs(at(2026, 12, 8, 23, 59)), now)).toBe('12/8')
    expect(ago(secs(at(2026, 12, 3, 9, 0)), now)).toBe('12/3')
    expect(ago(secs(at(2025, 1, 2, 9, 0)), now)).toBe('1/2')

    // Under an hour counts in minutes even across midnight.
    const early = at(2026, 12, 10, 0, 20)
    expect(ago(secs(at(2026, 12, 9, 23, 50)), early)).toBe('30m ago')
    // An hour or more before, and yesterday.
    expect(ago(secs(at(2026, 12, 9, 23, 10)), early)).toBe('yesterday')
  })
})
