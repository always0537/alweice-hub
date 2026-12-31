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
import { sessionPath, terminalPath } from '../paths'
import { partsIn, type Rect } from '../workspace/parts'
import {
  fileLinkState,
  isListed,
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

const TOGETHER_MS = 1000
const ASK_MS = 1000
const FILE_MS = 5000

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

function pathOf(tab: Tab): string | null {
  if (!isListed(tab)) return null
  return (tab.kind === 'session' ? sessionPath : terminalPath)(tab.machine, tab.id)
}

function holderOf(group: string, path: string): { id: string; key: string } | null {
  for (const [id, record] of groupRecords(group)) {
    if (id === 'main') continue
    const tab = tabsOf(record).find((t) => pathOf(t) === path)
    if (tab) return { id, key: tabKey(tab) }
  }
  return null
}

function takeOut(id: string, record: WindowRecord, keys: ReadonlySet<string>): WindowRecord | null {
  const left = withoutTabs(record, keys)
  if (left === null) dropRecord(id)
  else if (left !== record) putRecord(id, left)
  return left
}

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
    if (kept) takeOut(holder!.id, kept, new Set([sameKey(holder!.key)]))
    return readRecord('main')?.layout ?? null
  }
}

async function dropOthers(): Promise<void> {
  const others = [...recordsKept()].filter(([group]) => group !== me.value?.group)
  await Promise.all(
    others.map(async ([group, ids]) => {
      const there = await Promise.all(ids.map((id) => isOpen(id, { group })))
      if (!there.includes(true)) dropGroup(group)
    }),
  )
}

let due: string[] | null = null
let asking = false

export const isDue = (id: string): boolean => due?.includes(id) ?? false

const blocked = ref(0)
export const blockedWindows: Readonly<Ref<number>> = readonly(blocked)

const keysOf = (list: readonly Tab[]) => list.map((t) => sameKey(tabKey(t)))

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

async function fileOpened(): Promise<void> {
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

export async function reopenWindows(): Promise<void> {
  const ids = due
  if (ids === null || asking || !ready()) return
  asking = true
  await fileOpened()
  const answers = await Promise.all(ids.map((id) => isOpen(id, { ms: ASK_MS })))
  const screens = await screensNow()
  asking = false
  if (due !== ids) return reopenWindows()
  if (!ready()) return
  due = null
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
  putRecord(id, { ...kept, bounds, v: 1, at: Date.now(), waiting: true })
}

let scope: EffectScope | null = null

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

export function stopRestore(): void {
  scope?.stop()
  scope = null
  due = null
  blocked.value = 0
}
