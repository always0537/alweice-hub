// The group of windows closed last comes back (PRD-42 I10, ADR-42-3), from nothing but the records
// its windows kept of themselves: its main window's tabs are where a new main window starts, while
// there is no other one. Its detached windows open again once this one is signed in and unlocked,
// also when it was only loaded again: those still open are left alone. One the browser blocks is
// `waiting` in its record, with its tabs, and is tried again the next time the page is loaded; a tab
// of it that is opened somewhere else meanwhile is no longer its own.
import {
  effectScope,
  type EffectScope,
  nextTick,
  onScopeDispose,
  readonly,
  ref,
  type Ref,
  watch,
} from 'vue'
import { sessionPath } from '../paths'
import { partsIn, type Rect } from '../workspace/parts'
import {
  fileLinkState,
  type Layout,
  onFileAddress,
  type Tab,
  tabKey,
  tabs,
  waitingElsewhere,
} from '../workspace/tabs'
import { ready } from './life'
import { leftBefore, me, settled } from './me'
import { isOpen } from './messages'
import { besideThis, openWindow } from './open'
import {
  dropGroup,
  dropRecord,
  groupRecords,
  onRecords,
  putRecord,
  readRecord,
  recordsKept,
  sameKey,
  signedOut,
  type WindowRecord,
  withoutTabs,
} from './records'
import { screensNow } from './screens'

/** One whose page was left longer than this before the main window's was closed by the user. */
const TOGETHER_MS = 1000
/** How long a window may take to answer: one in the background may be slow. */
const ASK_MS = 1000
/** How long the file of the address may take to be found. */
const FILE_MS = 5000

/** The group whose main window was closed last; one that crashed did not say when. */
function closedLast(): string | null {
  let last: { group: string; at: number } | null = null
  for (const group of recordsKept().keys()) {
    const main = groupRecords(group).get('main')
    if (!main) continue
    const at = main.left ?? main.at
    if (last === null || at > last.at) last = { group, at }
  }
  return last?.group ?? null
}

const tabsOf = (record: WindowRecord): Tab[] => partsIn(record.layout.root).flatMap((p) => p.tabs)

/** The conversation whose address `path` is, in a detached window of `group`. */
function holderOf(group: string, path: string): { id: string; key: string } | null {
  for (const [id, record] of groupRecords(group)) {
    if (id === 'main') continue
    const tab = tabsOf(record).find(
      (t) => t.kind === 'session' && sessionPath(t.machine, t.id) === path,
    )
    if (tab) return { id, key: tabKey(tab) }
  }
  return null
}

/** Window `id`, which is not open, has the tabs `keys` no longer; without any it is not to open. */
function takeOut(id: string, record: WindowRecord, keys: ReadonlySet<string>): WindowRecord | null {
  const left = withoutTabs(record, keys)
  if (left === null) dropRecord(id)
  else if (left !== record) putRecord(id, left)
  return left
}

/**
 * For a new main window at the address `path`: what to do once it is known that there is no other
 * one. `join` makes this window the main one of the group it is given. The answer is what this
 * window starts from; `null` when there is no group. Asks at once, for no longer than the question
 * for other main windows takes.
 */
export function findLastGroup(
  path: string,
): (join: (group: string) => void) => Promise<Layout | null> {
  const group = closedLast()
  const holder = group === null ? null : holderOf(group, path)
  const holding = holder && isOpen(holder.id, { group: group! })
  return async (join) => {
    const isHeld = await holding
    if (group !== null) join(group)
    void dropOthers()
    if (group === null) return null
    const kept = holder && !isHeld ? readRecord(holder.id) : null
    // The address opens it here.
    if (kept) takeOut(holder!.id, kept, new Set([sameKey(holder!.key)]))
    return readRecord('main')?.layout ?? null
  }
}

/** Forgets the other groups, unless somebody of them is still there. */
async function dropOthers(): Promise<void> {
  const others = [...recordsKept()].filter(([group]) => group !== me.value?.group)
  await Promise.all(
    others.map(async ([group, ids]) => {
      const there = await Promise.all(ids.map((id) => isOpen(id, { group })))
      if (!there.includes(true)) dropGroup(group)
    }),
  )
}

/** The detached windows this page may still have to open; `null` once it did, or signed out. */
let due: string[] | null = null
let asking = false

/** Whether window `id` is still to be opened, unless it answers; known once `settled`. */
export const isDue = (id: string): boolean => due?.includes(id) ?? false

const blocked = ref(0)
/** How many windows are waiting for the browser to let them open; 0 until that was tried. */
export const blockedWindows: Readonly<Ref<number>> = readonly(blocked)

const keysOf = (list: readonly Tab[]) => list.map((t) => sameKey(tabKey(t)))

/**
 * Takes the tabs this window or an open one of its group has out of the windows waiting. Only the
 * main window does: two that write the same record would undo what the other one did.
 */
function dropOpened(): void {
  if (!me.value?.main || signedOut()) return
  const others = [...groupRecords()].filter(([id]) => id !== 'main')
  const open = others.flatMap(([, record]) => (record.waiting ? [] : keysOf(tabsOf(record))))
  const elsewhere = new Set([...keysOf(tabs.value), ...open])
  for (const [id, record] of others) if (record.waiting) takeOut(id, record, elsewhere)
  countBlocked()
}

function countBlocked(): void {
  const waiting = [...groupRecords().values()].filter((r) => r.waiting)
  blocked.value = due === null ? waiting.length : 0
}

/**
 * Notes which windows are to open again, `left` being when the main window's page was left. Done as
 * the page is loaded, though they open later: this page may be closed before it is unlocked, and by
 * the next one they would all seem closed long before the main window. Without a `left` of its own a
 * record is of a window to open, and is not cleared away as one the user closed (life.ts).
 */
function noteDue(left: number | null): void {
  due = []
  for (const [id, record] of groupRecords()) {
    if (id === me.value?.id) continue
    const { left: its, ...rest } = record
    if (its !== undefined && left !== null && left - its > TOGETHER_MS) {
      dropRecord(id)
      continue
    }
    if (its !== undefined) putRecord(id, rest)
    due.push(id)
  }
}

/** Settles once the file the address stands for is open here, or cannot be, or takes too long. */
async function fileOpened(): Promise<void> {
  // Just signed in or unlocked, the address is looked at in the same turn as this.
  await nextTick()
  const isComing = () =>
    onFileAddress() && (fileLinkState.state === 'resolving' || waitingElsewhere.value)
  if (!isComing()) return
  await new Promise<void>((resolve) => {
    const end = () => {
      clearTimeout(timer)
      stop()
      resolve()
    }
    const timer = setTimeout(end, FILE_MS)
    const stop = watch(isComing, end)
  })
}

const overlap = (a: Rect, b: Rect): boolean =>
  Math.min(a.x + a.width, b.x + b.width) > Math.max(a.x, b.x) &&
  Math.min(a.y + a.height, b.y + b.height) > Math.max(a.y, b.y)

/** Opens the detached windows of this group again, once for each time the page is loaded. */
export async function reopenWindows(): Promise<void> {
  const ids = due
  if (ids === null || asking || !ready()) return
  asking = true
  await fileOpened()
  const answers = await Promise.all(ids.map((id) => isOpen(id, { ms: ASK_MS })))
  const screens = await screensNow()
  asking = false
  if (due !== ids) return reopenWindows()
  // Locked meanwhile: all of it again on unlocking.
  if (!ready()) return
  due = null
  // One place in a group has a tab: what the address opened here, or what was opened since.
  const here = new Set(keysOf(tabs.value))
  ids.forEach((id, i) => {
    const kept = answers[i] ? null : readRecord(id)
    const record = kept && takeOut(id, kept, here)
    if (record) open(id, record, screens)
  })
  countBlocked()
}

function open(id: string, { layout, bounds, want }: WindowRecord, screens: Rect[]): void {
  const isSeen = bounds === null || screens.some((s) => overlap(s, bounds))
  const kept = { layout, ...(want && { want }) }
  if (openWindow({ ...kept, bounds: isSeen ? bounds : besideThis(bounds) }, id)) return
  // Where it was, not where it would have opened this time.
  putRecord(id, { ...kept, bounds, v: 1, at: Date.now(), waiting: true })
}

let scope: EffectScope | null = null

/** Knows from now on which windows `reopenWindows` is to open. */
export async function startRestore(): Promise<void> {
  await settled
  if (me.value === null || scope) return
  scope = effectScope(true)
  scope.run(() => {
    const begin = (left: number | null) => {
      if (!me.value?.main) return
      noteDue(left)
      countBlocked()
      void reopenWindows()
    }
    begin(leftBefore())
    watch(
      signedOut,
      (out) => {
        if (!out) return
        due = null
        blocked.value = 0
      },
      { immediate: true, flush: 'sync' },
    )
    watch(() => keysOf(tabs.value).join('\u0001'), dropOpened, { immediate: true })
    onScopeDispose(onRecords(dropOpened))
    // Back from another site the browser may show the page as it was, without loading it.
    let left: number | null = null
    const leave = () => (left = Date.now())
    const show = ({ persisted }: PageTransitionEvent) => {
      if (persisted) begin(left)
    }
    window.addEventListener('pagehide', leave)
    window.addEventListener('pageshow', show)
    onScopeDispose(() => {
      window.removeEventListener('pagehide', leave)
      window.removeEventListener('pageshow', show)
    })
  })
}

/** As a page that is closed (tests). */
export function stopRestore(): void {
  scope?.stop()
  scope = null
  due = null
  blocked.value = 0
}
