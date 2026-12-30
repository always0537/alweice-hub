// Browsers give a window opened from another, and a duplicated one, a copy of that one's
// `sessionStorage`, so an identity found there may be another window's.
import { computed, readonly, shallowRef, type Ref } from 'vue'
import { touchPrimary } from '../touch'
import { type Layout, renameWindow, setTabsStart, TABS_KEY, takeTabsLast } from '../workspace/tabs'
import { randomId } from './ask'
import { isTaken, loadedNow, otherMains, startMessages } from './messages'
import { dropRecord, readRecord } from './records'
import { findLastGroup } from './restore'

export interface Me {
  group: string
  id: string
  main: boolean
}

const mine = shallowRef<Me | null>(null)
export const me: Readonly<Ref<Me | null>> = readonly(mine) as Readonly<Ref<Me | null>>

export const detached: Readonly<Ref<boolean>> = computed(() => mine.value?.main === false)

let settle!: () => void
export const settled = new Promise<void>((resolve) => (settle = resolve))

const PREFIX = 'alweice.'
const asText = ({ group, id }: Pick<Me, 'group' | 'id'>) => `${group}.${id}`
export const nameOf = (which: Pick<Me, 'group' | 'id'>): string => PREFIX + asText(which)

function asMe(text: string): Me | null {
  const [, group, id] = /^([0-9a-f]{32})\.(main|[0-9a-f]{32})$/.exec(text) ?? []
  return group && id ? { group, id, main: id === 'main' } : null
}

function keptBy(): string | null {
  try {
    const kept = JSON.parse(sessionStorage.getItem(TABS_KEY) ?? 'null') as {
      v?: unknown
      window?: unknown
    } | null
    if (typeof kept !== 'object' || kept === null) return null
    if (!('v' in kept)) return 'old'
    return typeof kept.window === 'string' ? kept.window : null
  } catch {
    return null
  }
}

function be(next: Me): void {
  mine.value = next
  window.name = nameOf(next)
  if (next.main) window.__hubMain = window
}

const newMain = (): Me => ({ group: randomId(), id: 'main', main: true })

let left: number | null = null
export const leftBefore = (): number | null => left

export async function decideMe(path = location.pathname): Promise<void> {
  if (touchPrimary()) {
    settle()
    return
  }
  const keeper = keptBy()
  const name = window.name.startsWith(PREFIX) ? asMe(window.name.slice(PREFIX.length)) : null
  const found = name ?? asMe(keeper ?? '')
  be(found ?? newMain())
  const self = asText(me.value!)
  startMessages()
  if (found === null) {
    if (keeper === 'old') setTabsStart({ window: self })
    else {
      const startLast = findLastGroup(path)
      let layout: Layout | null = null
      if (!(await otherMains(loadedNow()))) layout = (await startLast(join)) ?? takeTabsLast()
      setTabsStart({ window: asText(me.value!), layout })
    }
    settle()
    return
  }
  const record = readRecord(found.id)
  left = record?.left ?? null
  setTabsStart(
    keeper === self ? { window: self } : { window: self, layout: record?.layout ?? null },
  )
  void isTaken(loadedNow()).then((taken) => {
    if (taken) becomeMain(false)
    settle()
  })
}

function join(group: string): void {
  be({ group, id: 'main', main: true })
  left = readRecord('main')?.left ?? null
}

export function becomeMain(keepTabs: boolean): void {
  if (me.value === null) return
  if (keepTabs) dropRecord(me.value.id)
  be(newMain())
  renameWindow(asText(me.value), keepTabs)
}
