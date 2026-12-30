import type { MachineId } from '../api'
import { texts } from '../texts'
import { MAIN, type Pane } from './panes'
import { baseName, parentOf, pathKey } from './path'
import { nameOf } from './transfers'

function upwards(m: MachineId, path: string): string[] {
  const out: string[] = []
  for (let at: string | null = path; at !== null; at = parentOf(m, at)) out.push(at)
  return out
}

function lastNames(m: MachineId, up: string[], depth: number): string {
  const [own, ...above] = up.slice(0, depth).map((at) => baseName(m, at))
  const slashed = above.map((name, i) =>
    i === up.length - 2 ? name.replace(/[\\/]+$/, '').replace(/\\/g, '/') : name,
  )
  return [...slashed.reverse(), own].join('/')
}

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
