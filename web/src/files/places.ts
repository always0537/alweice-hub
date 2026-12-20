// The files panel's Places (PRD-37 C5): the folders this machine's agents used last, as one list.
import type { MachineId, RecentFolder } from '../api'
import { pathKey } from './path'

/** The most recent folders Places lists, below Home. */
export const PLACES_MAX = 10

/**
 * Every agent's recent folders of machine `m` as one list, the one used last first: each folder
 * once (its latest use), without the home folder `home` (Places lists it first anyway).
 */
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
  // `sort` is stable: the same `used` keeps the order first seen.
  return [...best.values()].sort((a, b) => b.used - a.used).slice(0, PLACES_MAX)
}
