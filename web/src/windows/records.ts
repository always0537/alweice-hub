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
  at: number
  left?: number
  waiting?: true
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

export function readRecord(id: string): WindowRecord | null {
  if (me.value === null) return null
  try {
    return asRecord(localStorage.getItem(recordKey(me.value.group, id)))
  } catch {
    return null
  }
}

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
  }
  return found
}

export function recordsKept(): Map<string, string[]> {
  const found = new Map<string, string[]>()
  for (const key of keysKept()) {
    const [group = '', id = ''] = key.slice(PREFIX.length).split('.')
    found.set(group, [...(found.get(group) ?? []), id])
  }
  return found
}

export function sameKey(key: string): string {
  const [kind, machine, ...rest] = key.split('\u0000')
  return kind === 'file' ? `file\u0000${pathKey(machine!, rest.join('\u0000'))}` : key
}

export function whereIs(key: string): string | null {
  const wanted = sameKey(key)
  for (const [id, record] of groupRecords()) {
    if (id === me.value?.id || record.waiting) continue
    const tabs = partsIn(record.layout.root).flatMap((p) => p.tabs)
    if (tabs.some((t) => sameKey(tabKey(t)) === wanted)) return id
  }
  return null
}

export function withoutTabs(record: WindowRecord, keys: ReadonlySet<string>): WindowRecord | null {
  const has = (tab: Tab) => keys.has(sameKey(tabKey(tab)))
  const { want, ...rest } = record
  const inParts = partsIn(record.layout.root).flatMap((p) => p.tabs)
  const going = inParts.filter(has)
  const asksFor = want && !has(want.tab) ? want : undefined
  if (going.length === inParts.length && !asksFor) return null
  if (going.length === 0 && asksFor === want) return record
  const layout = going.reduce(
    (l, t) => withoutTab(l, tabKey(t), (ids) => ids[0]!),
    record.layout,
  )
  return asksFor ? { ...rest, layout, want: asksFor } : { ...rest, layout }
}

export function onRecords(fn: () => void): () => void {
  const heard = ({ key }: StorageEvent) => {
    if (me.value === null) return
    // `null`: the whole storage was cleared.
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
  }
}

export function putRecord(id: string, record: WindowRecord): void {
  if (me.value === null) return
  try {
    localStorage.setItem(recordKey(me.value.group, id), JSON.stringify(record))
  } catch {
    // Storage throws when it is full, or not allowed (private mode).
  }
}

/** A `storage` event tells only the other windows of a change. */
const wants = ref(0)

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
  }
}

export const dropGroup = (group: string): void => forget(recordKey(group, ''))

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

export function stopRecords(): void {
  scope?.stop()
  scope = null
}
