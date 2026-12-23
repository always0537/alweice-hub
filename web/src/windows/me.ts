// Which window this is (PRD-42, ADR-42-4): a main window, or one detached from it, in the group
// of that main window. Groups have nothing to do with each other. The browser keeps it: in
// `window.name`, which lasts as long as the window and is how others of its group get hold of it,
// and in what is kept of the window's tabs (sessionStorage), for when the name is gone.
//
// Browsers give a window opened from another, and a duplicated one, a copy of that one's
// `sessionStorage`, so an identity found there may be another window's: that is asked, and the
// one loaded later starts as a main window of its own.
//
// Phones and tablets have no such windows (PRD-42 decision 17): `me` stays `null` there, and so it
// does without `decideMe` (tests that mount only App); then nothing in this folder does anything.
import { computed, readonly, shallowRef, type Ref } from 'vue'
import { touchPrimary } from '../touch'
import { type Layout, renameWindow, setTabsStart, TABS_KEY, takeTabsLast } from '../workspace/tabs'
import { randomId } from './ask'
import { isTaken, loadedNow, otherMains, startMessages } from './messages'
import { dropRecord, readRecord } from './records'
import { findLastGroup } from './restore'

/** The id of a main window is `main`. */
export interface Me {
  group: string
  id: string
  main: boolean
}

const mine = shallowRef<Me | null>(null)
export const me: Readonly<Ref<Me | null>> = readonly(mine) as Readonly<Ref<Me | null>>

/** This window has only its tabs: no sidebar and no files panel. */
export const detached: Readonly<Ref<boolean>> = computed(() => mine.value?.main === false)

let settle!: () => void
/** Settles once it is known that no other window has the same identity. Never rejects. */
export const settled = new Promise<void>((resolve) => (settle = resolve))

const PREFIX = 'alweice.'
const asText = ({ group, id }: Pick<Me, 'group' | 'id'>) => `${group}.${id}`
/** The `window.name` of a window. */
export const nameOf = (which: Pick<Me, 'group' | 'id'>): string => PREFIX + asText(which)

/** `<group>.<id>`; `null` for anything else, as a name another site left. */
function asMe(text: string): Me | null {
  const [, group, id] = /^([0-9a-f]{32})\.(main|[0-9a-f]{32})$/.exec(text) ?? []
  return group && id ? { group, id, main: id === 'main' } : null
}

/** What is kept of the tabs: whose they are, or `old` when an older Hub kept them. */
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
  // For the windows opened from this one; a detached one puts there the one it finds (life.ts).
  if (next.main) window.__hubMain = window
}

const newMain = (): Me => ({ group: randomId(), id: 'main', main: true })

let left: number | null = null
/**
 * When this window's page was left the last time, as its record said when this one was loaded; for a
 * new main window that goes on with a group, when that one's main window was.
 */
export const leftBefore = (): number | null => left

/**
 * Before the router is made, and only once: which window this is, and where its tabs start. The
 * identity is there when this returns; App is to be mounted once the promise settles, which waits
 * only for a new main window: it starts without tabs while there is another main window, and else
 * goes on with the group closed last (restore.ts). `path` is the address's. Never rejects.
 */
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
    // Tabs an older Hub kept are this window's own: it is no new one.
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
  // Tabs kept by another window came with the copy: not this one's.
  setTabsStart(
    keeper === self ? { window: self } : { window: self, layout: record?.layout ?? null },
  )
  void isTaken(loadedNow()).then((taken) => {
    if (taken) becomeMain(false)
    settle()
  })
}

/** This new main window is the one of `group`; it wrote no record in its own yet. */
function join(group: string): void {
  be({ group, id: 'main', main: true })
  left = readRecord('main')?.left ?? null
}

/**
 * This window is a new main window in a group of its own from now on, with its tabs or, without
 * `keepTabs`, only the one its address stands for: the others are of the window this is a copy of,
 * and so is the record.
 */
export function becomeMain(keepTabs: boolean): void {
  if (me.value === null) return
  if (keepTabs) dropRecord(me.value.id)
  be(newMain())
  renameWindow(asText(me.value), keepTabs)
}
