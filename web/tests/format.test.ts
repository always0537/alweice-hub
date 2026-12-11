import { describe, expect, it } from 'vitest'
import { formatTokens, levelOfBp, percentOfBp, usageLevel, usagePercent } from '../src/format'

describe('format', () => {
  it('token counts follow decision 15', () => {
    const cases: [number, string][] = [
      [0, '0'],
      [850, '850'],
      [999, '999'],
      [1000, '1k'],
      [1499, '1k'],
      [1500, '2k'],
      [46210, '46k'],
      [200000, '200k'],
      [999499, '999k'],
      [999500, '1M'],
      [1000000, '1M'],
      [1048576, '1M'],
      [1049999, '1M'],
      [1050000, '1.1M'],
      [1500000, '1.5M'],
      [12345678, '12.3M'],
    ]
    for (const [n, shown] of cases) expect(formatTokens(n), String(n)).toBe(shown)
  })

  it('percent and level follow decision 15', () => {
    const cases: [number, number, number, 'normal' | 'caution' | 'error'][] = [
      [46210, 200000, 23, 'normal'],
      [160000, 200000, 80, 'caution'],
      [159999, 200000, 79, 'normal'],
      [189999, 200000, 94, 'caution'],
      [190000, 200000, 95, 'error'],
      [206000, 200000, 103, 'error'],
      [0, 1048576, 0, 'normal'],
      [29, 100, 29, 'normal'],
      [57, 100, 57, 'normal'],
    ]
    for (const [used, size, percent, level] of cases) {
      const at = `${used}/${size}`
      expect(usagePercent(used, size), at).toBe(percent)
      expect(usageLevel(used, size), at).toBe(level)
    }
  })

  it('basis points follow decision 15', () => {
    const levels: [number, 'normal' | 'caution' | 'error'][] = [
      [7999, 'normal'],
      [8000, 'caution'],
      [9499, 'caution'],
      [9500, 'error'],
      [10350, 'error'],
    ]
    for (const [bp, level] of levels) expect(levelOfBp(bp), String(bp)).toBe(level)
    const percents: [number, number][] = [
      [0, 0],
      [999, 9],
      [1000, 10],
      [2010, 20],
      [8680, 86],
      [9999, 99],
      [10350, 103],
    ]
    for (const [bp, percent] of percents) expect(percentOfBp(bp), String(bp)).toBe(percent)
  })
})
