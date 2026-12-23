// The record each window keeps of its tabs and its place on the screen (PRD-42, ADR-42-3), in
// localStorage, where the others of its group find it. Every window writes its own; nobody is in
// charge. A window that crashed leaves its record: whoever acts on one asks first whether that
// window is still there (`isOpen`). Without room or permission to write, a window goes on as
// before, and the others do not find it.
//
// Every read is from the storage: other windows write there at any time.
import { effectScope, type EffectScope, onScopeDispose, ref, watch } from 'vue'
import { pathKey } from '../files/path'
import { session } from '../session'
import { asTab, fieldsOf, partsIn, readLayout, withoutTab } from '../workspace/parts'
import { layout, type Layout, type Tab, tabKey } from '../workspace/tabs'
import { me, settled } from './me'

export interface WindowRecord {
  v: 1
  layout: Layout
  /** `width` and `height` are of the page, without the browser's own bars. */
  bounds: { x: number; y: number; width: number; height: number } | null
  /** When it was written last. */
  at: number
  /** When its page was left: closed, or loaded again, which takes this away. */
  left?: number
  /** It should be open, and the browser did not let it be; written by the main window. */
  waiting?: true
  /** The tab a new window is to ask another one for. */
  want?: { from: string; key: string; tab: Tab; nonce: string }
}

const PREFIX = 'alweice-hub-win.'
/** The browser does not tell when a window is moved. */
const BOUNDS_MS = 2000

const recordKey = (group: string, id: string) => `${PREFIX}${group}.${id}`

function asBounds(x: unknown): WindowRecord['bounds'] {
  const b = fieldsOf(x)
  const all = [b?.x, b?.y, b?.width, b?.height]
  if (!all.every((n) => Number.isFinite(n))) return null
  const [left, top, width, height] = all as [number, number, number, number]
  return { x: left, y: top, width, height }
}

function asWant(x: unknown): WindowRecord['want'] {
  const w = fieldsOf(x)
  const tab = asTab(w?.tab)
  if (w === null || tab === null) return undefined
  const { from, key, nonce } = w
  if (typeof from !== 'string' || typeof key !== 'string' || typeof nonce !== 'string') return undefined
  return { from, key, tab, nonce }
}

function asRecord(text: string | null): WindowRecord | null {
  let saved: unknown
  try {
    saved = JSON.parse(text ?? 'null')
  } catch {
    return null
  }
  const r = fieldsOf(saved)
  const kept = r?.v === 1 ? readLayout(r.layout) : null
  if (r === null || kept === null || typeof r.at !== 'number') return null
  const out: WindowRecord = { v: 1, layout: kept, bounds: asBounds(r.bounds), at: r.at }
  if (typeof r.left === 'number') out.left = r.left
  if (r.waiting === true) out.waiting = true
  const want = asWant(r.want)
  if (want) out.want = want
  return out
}

/** Window `id`'s record in this window's group. */
export function readRecord(id: string): WindowRecord | null {
  if (me.value === null) return null
  try {
    return asRecord(localStorage.getItem(recordKey(me.value.group, id)))
  } catch {
    return null
  }
}

/** The records of a group (this window's, its own among them), by the window's id. */
export function groupRecords(group = me.value?.group): Map<string, WindowRecord> {
  const found = new Map<string, WindowRecord>()
  if (me.value === null || group === undefined) return found
  const prefix = recordKey(group, '')
  try {
    for (let i = 0; i < localStorage.length; i++) {
      const key = localStorage.key(i)
      if (!key?.startsWith(prefix)) continue
      const record = asRecord(localStorage.getItem(key))
      if (record) found.set(key.slice(prefix.length), record)
    }
  } catch {
    // Not allowed to read: as if there were none.
  }
  return found
}

/** The ids of the windows with a record, by group; also of records that cannot be read. */
export function recordsKept(): Map<string, string[]> {
  const found = new Map<string, string[]>()
  for (const key of keysKept()) {
    const [group = '', id = ''] = key.slice(PREFIX.length).split('.')
    found.set(group, [...(found.get(group) ?? []), id])
  }
  return found
}

/** What every way to write `key` (a `tabKey`) has in common: a file's path may be spelled anyhow. */
export function sameKey(key: string): string {
  const [kind, machine, ...rest] = key.split('\u0000')
  return kind === 'file' ? `file\u0000${pathKey(machine!, rest.join('\u0000'))}` : key
}

/** The other window of this group that has the tab; not one still to be opened. */
export function whereIs(key: string): string | null {
  const wanted = sameKey(key)
  for (const [id, record] of groupRecords()) {
    if (id === me.value?.id || record.waiting) continue
    const tabs = partsIn(record.layout.root).flatMap((p) => p.tabs)
    if (tabs.some((t) => sameKey(tabKey(t)) === wanted)) return id
  }
  return null
}

/**
 * `record` without the tabs `keys` (by `sameKey`), neither there nor still to be asked for; the same
 * one when it has none of them, `null` when nothing is left.
 */
export function withoutTabs(record: WindowRecord, keys: ReadonlySet<string>): WindowRecord | null {
  const has = (tab: Tab) => keys.has(sameKey(tabKey(tab)))
  const { want, ...rest } = record
  const inParts = partsIn(record.layout.root).flatMap((p) => p.tabs)
  const going = inParts.filter(has)
  const asksFor = want && !has(want.tab) ? want : undefined
  if (going.length === inParts.length && !asksFor) return null
  if (going.length === 0 && asksFor === want) return record
  // Which part was used last there is not kept: the first one is the current one then.
  const layout = going.reduce(
    (l, t) => withoutTab(l, tabKey(t), (ids) => ids[0]!),
    record.layout,
  )
  return asksFor ? { ...rest, layout, want: asksFor } : { ...rest, layout }
}

/** `fn` hears that another window changed a record of this group. */
export function onRecords(fn: () => void): () => void {
  const heard = ({ key }: StorageEvent) => {
    if (me.value === null) return
    // No key: everything was cleared.
    if (key === null || key.startsWith(recordKey(me.value.group, ''))) fn()
  }
  window.addEventListener('storage', heard)
  return () => window.removeEventListener('storage', heard)
}

export function dropRecord(id: string): void {
  if (me.value === null) return
  try {
    localStorage.removeItem(recordKey(me.value.group, id))
  } catch {
    // Nothing is kept there, then.
  }
}

/** Only for a window that is not open yet: an open one writes its own. */
export function putRecord(id: string, record: WindowRecord): void {
  if (me.value === null) return
  try {
    localStorage.setItem(recordKey(me.value.group, id), JSON.stringify(record))
  } catch {
    // Full, or not allowed: the others do not find that window.
  }
}

// This window's own

/** Goes up when this window changes its own `want`, of which the browser tells only the others. */
const wants = ref(0)

/** The tab this window still has to ask for. */
export function myWant(): WindowRecord['want'] | null {
  void wants.value
  return (me.value && readRecord(me.value.id)?.want) ?? null
}

export function clearWant(): void {
  const before = me.value && readRecord(me.value.id)
  if (!me.value || !before) return
  const { want: _, ...rest } = before
  putRecord(me.value.id, rest)
  wants.value++
}

/** Nothing is written from then on, by a page being left either, until signed in again. */
export const signedOut = (): boolean => session.phase === 'ready' && !session.signedIn

function keysKept(): string[] {
  try {
    const keys = Array.from({ length: localStorage.length }, (_, i) => localStorage.key(i))
    return keys.flatMap((key) => (key?.startsWith(PREFIX) ? [key] : []))
  } catch {
    return []
  }
}

function forget(prefix: string): void {
  try {
    for (const key of keysKept()) if (key.startsWith(prefix)) localStorage.removeItem(key)
  } catch {
    // Nothing kept that could be forgotten.
  }
}

/** Every record of a group nobody is there of. */
export const dropGroup = (group: string): void => forget(recordKey(group, ''))

/** The records of every group: each window does this as it learns that it is signed out. */
const forgetAll = () => forget(PREFIX)

function boundsNow(): WindowRecord['bounds'] {
  return {
    x: window.screenX,
    y: window.screenY,
    width: window.innerWidth,
    height: window.innerHeight,
  }
}

let scope: EffectScope | null = null
/** The page was left, and is shown again only when the browser brings it back as it was. */
let left: number | null = null
let boundsWritten = ''

function write(): void {
  if (me.value === null || signedOut()) return
  const bounds = boundsNow()
  boundsWritten = JSON.stringify(bounds)
  const record: WindowRecord = { v: 1, layout: layout.value, bounds, at: Date.now() }
  if (left !== null) record.left = left
  const want = readRecord(me.value.id)?.want
  if (want) record.want = want
  putRecord(me.value.id, record)
}

function writeBounds(): void {
  if (JSON.stringify(boundsNow()) !== boundsWritten) write()
}

/**
 * Keeps this window's record from now on. `startTabs` was called before; nothing is written until
 * the identity is settled, as the record may be the one of the window this is a copy of.
 */
export async function startRecords(): Promise<void> {
  await settled
  if (me.value === null || scope) return
  scope = effectScope(true)
  scope.run(() => {
    watch([layout, me, signedOut], write, { immediate: true })
    watch(
      signedOut,
      (out) => {
        if (out) forgetAll()
      },
      { immediate: true },
    )
    const leave = () => {
      left = Date.now()
      write()
    }
    const show = ({ persisted }: PageTransitionEvent) => {
      if (!persisted) return
      left = null
      write()
    }
    // Also when the record is gone: another window took this one for closed.
    const tick = () => {
      if (me.value && readRecord(me.value.id) === null) write()
      else writeBounds()
    }
    window.addEventListener('resize', writeBounds)
    window.addEventListener('blur', writeBounds)
    window.addEventListener('pagehide', leave)
    window.addEventListener('pageshow', show)
    const timer = setInterval(tick, BOUNDS_MS)
    onScopeDispose(() => {
      window.removeEventListener('resize', writeBounds)
      window.removeEventListener('blur', writeBounds)
      window.removeEventListener('pagehide', leave)
      window.removeEventListener('pageshow', show)
      clearInterval(timer)
    })
  })
}

/** As a page that is closed (tests). */
export function stopRecords(): void {
  scope?.stop()
  scope = null
}
