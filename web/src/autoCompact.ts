import type { SelectOption } from './components/ui/Select.vue'
import { texts } from './texts'

const PERCENTS = [20, 25, 30, 35, 40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90]

export function thresholdOptions(current: number | null): SelectOption[] {
  const thresholds = new Set([0, ...PERCENTS])
  if (current !== null) thresholds.add(current)
  return [...thresholds]
    .sort((a, b) => a - b)
    .map((threshold) => ({ id: String(threshold), label: texts.autoCompactAt(threshold) }))
}
