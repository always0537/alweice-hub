// What each file list is called on its tab (PRD-43): the main one by a fixed name, one added by its
// root's folder, with as many folders above it as it takes to tell it from the others.
import type { MachineId } from '../api'
import { texts } from '../texts'
import { MAIN, type Pane } from './panes'
import { baseName, parentOf, pathKey } from './path'
import { nameOf } from './transfers'

/** `path` and the folders it is in, from itself up to its root. */
function upwards(m: MachineId, path: string): string[] {
  const out: string[] = []
  for (let at: string | null = path; at !== null; at = parentOf(m, at)) out.push(at)
  return out
}

/** The last `depth` names of the path `up` goes up from; its root, reached on the way, is `D:`. */
function lastNames(m: MachineId, up: string[], depth: number): string {
  const [own, ...above] = up.slice(0, depth).map((at) => baseName(m, at))
  const slashed = above.map((name, i) =>
    i === up.length - 2 ? name.replace(/[\\/]+$/, '').replace(/\\/g, '/') : name,
  )
  return [...slashed.reverse(), own].join('/')
}

/**
 * The names of `list`, in its order. Two are the same only for the same folder open twice, or
 * when nothing in their paths and machines tells them apart.
 */
export function paneNames(list: readonly Pick<Pane, 'id' | 'location'>[]): string[] {
  const added = list.map(({ id, location: loc }) =>
    id === MAIN || !loc
      ? null
      : {
          m: loc.machine,
          place: pathKey(loc.machine, loc.root),
          up: upwards(loc.machine, loc.root),
          depth: 1,
        },
  )
  for (;;) {
    const names = added.map((a) => {
      if (!a) return texts.mainPanel
      const folder = lastNames(a.m, a.up, a.depth)
      return a.m === 'local' ? folder : `${folder} · ${nameOf(a.m)}`
    })
    const alike = added.filter(
      (a, i) =>
        a !== null &&
        a.depth < a.up.length &&
        names.some((other, j) => other === names[i] && added[j]?.place !== a.place),
    )
    if (alike.length === 0) return names
    for (const a of alike) a!.depth++
  }
}
