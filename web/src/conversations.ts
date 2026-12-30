import { effectScope, onScopeDispose, reactive, watch, type EffectScope } from 'vue'
import { ApiError, getItems, Unreachable, type ItemsView, type MachineId } from './api'
import { applyEvent } from './conversation'
import {
  onMachineEvent,
  onMachineResync,
  onResync,
  onSessionEvent,
  type MachineEvent,
  type SessionEvent,
} from './events'
import { machinesState } from './machines'
import { onResumeEnd, resumeState } from './resume'
import { registerTabSeq, removeSessions, replaceSessionFrom, sessionsOf } from './sessions'

export interface CachedConversation {
  machine: MachineId
  id: string
  status: 'loading' | 'ready' | 'failed'
  view: ItemsView | null
  ui: ConversationUi | null
}

export interface ConversationUi {
  anchor: { block: string; offset: number } | null
  openGroups: number[]
  thinkingLater: number[]
  runningTurnAtLeave: number | null
}

const KEEP_ENDED = 20
const MAX_READS = 2

interface Reading {
  sent: boolean
  needSeq: number | null
  voided: boolean
  early: SessionEvent[]
  waiters: ((ok: boolean) => void)[]
}

type Key = string
const keyOf = (m: MachineId, id: string): Key => `${m}/${id}`

const entries = new Map<Key, CachedConversation>()
const readings = new Map<Key, Reading>()
let queue: Key[] = []
let active = 0
let pumping = false
const displayed = new Set<Key>()
const shownAt = new Map<Key, number>()
let shownCount = 0
const uiToCome = new Map<Key, ConversationUi>()
const leaving = new Map<Key, (() => void)[]>()
let generation = 0
const latestSeq = new Map<MachineId, number>()
let scope: EffectScope | null = null
let lastLive = new Set<Key>()
let kept = new Set<Key>()

export function openConversation(id: string, m: MachineId = 'local'): CachedConversation {
  const key = keyOf(m, id)
  displayed.add(key)
  let entry = entries.get(key)
  if (!entry) {
    entry = create(m, id)
    ask(key, true)
    evict()
  } else if (entry.status === 'failed') {
    entry.status = 'loading'
    ask(key, true)
  }
  if (queue.includes(key)) queue = [key, ...queue.filter((q) => q !== key)]
  return entry
}

export function peekConversation(id: string, m: MachineId = 'local'): CachedConversation | null {
  return entries.get(keyOf(m, id)) ?? null
}

export function releaseConversation(id: string, m: MachineId = 'local'): void {
  const key = keyOf(m, id)
  left(key)
  if (entries.get(key)?.view?.unavailable) drop(key)
  evict()
}

function left(key: Key): void {
  displayed.delete(key)
  const waiting = leaving.get(key) ?? []
  leaving.delete(key)
  for (const resolve of waiting) resolve()
}

export function conversationLeft(id: string, m: MachineId = 'local'): Promise<void> {
  const key = keyOf(m, id)
  if (!displayed.has(key)) return Promise.resolve()
  return new Promise((resolve) => leaving.set(key, [...(leaving.get(key) ?? []), resolve]))
}

export function rememberUi(id: string, m: MachineId, ui: ConversationUi): void {
  const key = keyOf(m, id)
  const entry = entries.get(key)
  if (entry) entry.ui = ui
  else uiToCome.set(key, ui)
}

export function markShown(id: string, m: MachineId = 'local'): void {
  const key = keyOf(m, id)
  if (entries.has(key)) shownAt.set(key, ++shownCount)
  evict()
}

export function refreshConversation(id: string, m: MachineId = 'local'): Promise<boolean> {
  return refreshKey(keyOf(m, id))
}

function refreshKey(key: Key): Promise<boolean> {
  const entry = entries.get(key)
  if (!entry) return Promise.resolve(false)
  return new Promise((resolve) => {
    const r = readings.get(key)
    if (r) {
      if (r.sent) r.needSeq = Math.max(r.needSeq ?? 0, latestSeq.get(entry.machine) ?? 0)
      r.waiters.push(resolve)
      return
    }
    ask(key, false).waiters.push(resolve)
  })
}

export function setKeptConversations(list: readonly { machine: MachineId; id: string }[]): void {
  kept = new Set(list.map((c) => keyOf(c.machine, c.id)))
  evict()
}

export function startConversationCache(): void {
  if (scope) return
  scope = effectScope(true)
  scope.run(() => {
    onScopeDispose(onSessionEvent(onEvent))
    onScopeDispose(onResync(() => onResyncEvent('local')))
    onScopeDispose(onMachineResync(onResyncEvent))
    onScopeDispose(onMachineEvent(onMachine))
    onScopeDispose(onResumeEnd(pump))
    watch(() => [...liveIds()], preload, { immediate: true })
  })
}

export function resetConversationCache(): void {
  generation++
  scope?.stop()
  scope = null
  for (const key of [...entries.keys()]) drop(key)
  readings.clear()
  queue = []
  active = 0
  for (const key of [...displayed]) left(key)
  uiToCome.clear()
  shownAt.clear()
  shownCount = 0
  latestSeq.clear()
  lastLive = new Set()
}

function create(m: MachineId, id: string): CachedConversation {
  const entry: CachedConversation = reactive<CachedConversation>({
    machine: m,
    id,
    status: 'loading',
    view: null,
    ui: uiToCome.get(keyOf(m, id)) ?? null,
  })
  uiToCome.delete(keyOf(m, id))
  entries.set(keyOf(m, id), entry)
  return entry
}

function ask(key: Key, first: boolean): Reading {
  let r = readings.get(key)
  if (!r) {
    r = { sent: false, needSeq: null, voided: false, early: [], waiters: [] }
    readings.set(key, r)
    queue = first ? [key, ...queue] : [...queue, key]
  }
  pump()
  return r
}

function held(key: Key): boolean {
  const entry = entries.get(key)
  return entry !== undefined && resumeState(entry.machine, entry.id).resuming
}

function pump() {
  if (pumping) return
  pumping = true
  queueMicrotask(() => {
    pumping = false
    while (active < MAX_READS) {
      const at = queue.findIndex((key) => !held(key))
      if (at === -1) return
      const key = queue.splice(at, 1)[0]!
      const r = readings.get(key)
      if (!r || r.sent || !entries.has(key)) continue
      active++
      r.sent = true
      send(key, r)
    }
  })
}

function send(key: Key, r: Reading) {
  const entry = entries.get(key)!
  const quiet = !(displayed.has(key) && entry.view === null)
  const mine = generation
  getItems(entry.id, { quiet }, entry.machine).then(
    (answer) => {
      if (mine === generation) landed(key, r, answer)
    },
    (e: unknown) => {
      if (mine === generation) failed(key, r, e, quiet)
    },
  )
}

function sendAgain(key: Key, r: Reading) {
  if (!held(key)) return send(key, r)
  r.sent = false
  active--
  queue = [key, ...queue]
  pump()
}

function current(key: Key, r: Reading): CachedConversation | null {
  return readings.get(key) === r ? (entries.get(key) ?? null) : null
}

function finish(key: Key, r: Reading, ok: boolean) {
  if (readings.get(key) === r) readings.delete(key)
  active--
  pump()
  for (const resolve of r.waiters.splice(0)) resolve(ok)
}

function landed(key: Key, r: Reading, answer: ItemsView) {
  const entry = current(key, r)
  if (!entry) return finish(key, r, false)
  if (r.voided) {
    r.voided = false
    r.needSeq = null
    return sendAgain(key, r)
  }
  const seq = answer.seq
  let again = false
  for (const e of r.early) {
    if (e.seq > seq && applyEvent(answer, e) === 'read-again') again = true
  }
  entry.view = answer
  entry.status = 'ready'
  replaceSessionFrom(answer.session, answer.seq, entry.machine)
  registerTabSeq(entry.id, answer.seq, entry.machine)
  if (r.needSeq !== null && seq < r.needSeq) {
    r.needSeq = null
    r.early = []
    return sendAgain(key, r)
  }
  finish(key, r, true)
  if (again) void refreshKey(key)
}

function failed(key: Key, r: Reading, e: unknown, quiet: boolean) {
  const entry = current(key, r)
  if (!entry) return finish(key, r, false)
  if (e instanceof ApiError && e.status === 404) {
    removeSessions([entry.id], entry.machine)
    drop(key)
    return finish(key, r, false)
  }
  if (quiet && e instanceof Unreachable && displayed.has(key) && entry.view === null) {
    r.voided = false
    return sendAgain(key, r)
  }
  r.voided = false
  if (entry.view === null) entry.status = 'failed'
  finish(key, r, false)
}

function drop(key: Key) {
  entries.delete(key)
  queue = queue.filter((q) => q !== key)
  left(key)
  shownAt.delete(key)
  const r = readings.get(key)
  if (!r) return
  readings.delete(key)
  for (const resolve of r.waiters.splice(0)) resolve(false)
}

function onEvent(e: SessionEvent) {
  latestSeq.set(e.machine, Math.max(latestSeq.get(e.machine) ?? 0, e.seq))
  const key = keyOf(e.machine, e.session)
  const entry = entries.get(key)
  if (!entry) return
  if (e.type === 'session.removed') return drop(key)
  const r = readings.get(key)
  if (r?.sent) r.early.push(e)
  const view = entry.view
  if (view === null || e.seq <= view.seq) return
  if (applyEvent(view, e) === 'read-again') void refreshKey(key)
}

function onMachine(e: MachineEvent) {
  if (e.type !== 'machine.removed' || e.id === null) return
  for (const [key, entry] of [...entries]) if (entry.machine === e.id) drop(key)
  latestSeq.delete(e.id)
}

function liveIds(): Set<Key> {
  const live = new Set<Key>()
  for (const m of machinesState.order) {
    const st = sessionsOf(m)
    if (st.offline || st.incompatible) continue
    for (const s of st.sessions ?? []) if (s.state !== 'ended') live.add(keyOf(m, s.id))
  }
  return live
}

function preload(keys: Key[]) {
  const live = new Set(keys)
  for (const key of live) {
    if (!entries.has(key)) {
      const at = key.lastIndexOf('/')
      create(key.slice(0, at), key.slice(at + 1))
      ask(key, false)
    } else if (!lastLive.has(key)) {
      void refreshKey(key)
    }
  }
  lastLive = live
  evict()
}

function onResyncEvent(m: MachineId) {
  latestSeq.delete(m)
  const live = liveIds()
  for (const [key, entry] of [...entries]) {
    if (entry.machine !== m) continue
    if (live.has(key) || displayed.has(key)) {
      const r = readings.get(key)
      if (r?.sent) {
        r.voided = true
        r.needSeq = null
      } else void refreshKey(key)
    } else drop(key)
  }
}

function evict() {
  const live = liveIds()
  const ended = [...entries.keys()].filter((key) => !live.has(key) && !kept.has(key))
  const extra = ended.length - KEEP_ENDED
  if (extra <= 0) return
  ended
    .filter((key) => !displayed.has(key))
    .sort((a, b) => (shownAt.get(a) ?? 0) - (shownAt.get(b) ?? 0))
    .slice(0, extra)
    .forEach(drop)
}
