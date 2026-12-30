export function formatTokens(n: number): string {
  if (n < 1000) return String(n)
  if (n < 1_000_000) {
    const k = Math.round(n / 1000)
    return k >= 1000 ? '1M' : `${k}k`
  }
  return `${Math.round(n / 100_000) / 10}M`
}

export type UsageLevel = 'normal' | 'caution' | 'error'

export function percentOfBp(bp: number): number {
  return Math.floor(bp / 100)
}

export function levelOfBp(bp: number): UsageLevel {
  if (bp >= 9500) return 'error'
  if (bp >= 8000) return 'caution'
  return 'normal'
}

export function bpOf(used: number, size: number): number {
  return Math.floor((used * 10000) / size)
}

/** Multiplied before divided, so 29 of 100 is 29 and not 28. */
export function usagePercent(used: number, size: number): number {
  return percentOfBp(bpOf(used, size))
}

export function usageLevel(used: number, size: number): UsageLevel {
  return levelOfBp(bpOf(used, size))
}
