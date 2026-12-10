// Numbers as the conversation shows them (PRD-12 decision 15).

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

/**
 * How much of the context is used, in whole percent rounded down and not capped at 100.
 * Multiplied before divided, so 29 of 100 is 29 and not 28.
 */
export function usagePercent(used: number, size: number): number {
  return Math.floor((used * 100) / size)
}

/** The color of the usage: caution from 80% and error from 95%, compared on the raw values. */
export function usageLevel(used: number, size: number): 'normal' | 'caution' | 'error' {
  if (used * 100 >= size * 95) return 'error'
  if (used * 100 >= size * 80) return 'caution'
  return 'normal'
}
