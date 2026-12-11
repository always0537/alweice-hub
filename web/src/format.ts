// Numbers as the conversation shows them (PRD-12 decision 15). Percents travel as basis points
// (1 bp = 0.01 %), so rounding down never trips on floating point.

/**
 * A token count: as is under 1,000 (`850`), whole thousands under a million (`46k`; one that
 * rounds to 1000k is `1M`), and millions to one decimal without a trailing `.0` (`1M`, `1.5M`).
 */
export function formatTokens(n: number): string {
  if (n < 1000) return String(n)
  if (n < 1_000_000) {
    const k = Math.round(n / 1000)
    return k >= 1000 ? '1M' : `${k}k`
  }
  return `${Math.round(n / 100_000) / 10}M`
}

export type UsageLevel = 'normal' | 'caution' | 'error'

/** Whole percent of basis points, rounded down and not capped at 100. */
export function percentOfBp(bp: number): number {
  return Math.floor(bp / 100)
}

/** The color of a use in basis points: caution from 80% and error from 95%, on the raw value. */
export function levelOfBp(bp: number): UsageLevel {
  if (bp >= 9500) return 'error'
  if (bp >= 8000) return 'caution'
  return 'normal'
}

/** `used` of `size` in basis points, rounded down. */
export function bpOf(used: number, size: number): number {
  return Math.floor((used * 10000) / size)
}

/**
 * How much of the context is used, in whole percent rounded down and not capped at 100.
 * Multiplied before divided, so 29 of 100 is 29 and not 28.
 */
export function usagePercent(used: number, size: number): number {
  return percentOfBp(bpOf(used, size))
}

/** The color of the usage: caution from 80% and error from 95%, compared on the raw values. */
export function usageLevel(used: number, size: number): UsageLevel {
  return levelOfBp(bpOf(used, size))
}
