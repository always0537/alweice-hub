import type { MachineId, RecentFolder } from '../api'
import { pathKey } from './path'

export const PLACES_MAX = 10

export function mergePlaces(
  m: MachineId,
  home: string | null,
  lists: RecentFolder[][],
): RecentFolder[] {
  const homeKey = home === null ? null : pathKey(m, home)
  const best = new Map<string, RecentFolder>()
  for (const f of lists.flat()) {
    const key = pathKey(m, f.path)
    if (key === homeKey) continue
    const seen = best.get(key)
    if (!seen || f.used > seen.used) best.set(key, f)
  }
  return [...best.values()].sort((a, b) => b.used - a.used).slice(0, PLACES_MAX)
}
