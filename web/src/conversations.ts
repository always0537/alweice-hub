// The conversations this tab keeps (PRD-14): for each, the snapshot the core gave with the
// session's events applied since. Every live conversation is loaded ahead and follows the
// events; of the ended ones, the 20 shown last are kept, besides those open as tabs (PRD-37),
// which are never dropped for that. Each also holds how the conversation
// window looked when it was left, which this module stores but never reads. Kept in memory only,
// and forgotten on signing out.
//
// A conversation is one of a machine's (PRD-33): the cache keeps them by machine and id, follows
// each machine's events by its own `seq`, and reads them through that machine. Those of a machine
// that is offline or incompatible are not loaded ahead; a removed machine's are forgotten.
//
// While a conversation is being resumed (PRD-48) it is not read: for some agents reading the
// history starts a process of its own beside the one starting. Its read waits, without taking a
// slot, until the resume ends either way; a read already out is left alone.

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

/** A conversation in the cache. Reactive; the cache updates `view` in place. */
export interface CachedConversation {
  /** The machine it is on. */
  machine: MachineId
  id: string
  /**
   * 'loading': no content yet (first read); 'ready': `view` can be drawn; 'failed': the read
   * failed and there is no older content.
   */
  status: 'loading' | 'ready' | 'failed'
  /** The latest content; while it is read again in the background, the old one stays until the new one arrives. */
  view: ItemsView | null
  /** How the conversation window looked, as it stored it; `null` before it was first shown. */
  ui: ConversationUi | null
}

/** How the conversation window looked when it was left; stored here, read only by the window. */
export interface ConversationUi {
  /**
   * Where it was scrolled to: the key of the topmost visible block and the offset (px) of its top
   * from the top of the scrolled area; `null` at the bottom (it comes back at the bottom).
   */
  anchor: { block: string; offset: number } | null
  openGroups: number[]
  /** Turns that ended with their thinking still shown, waiting for the reader to come back down. */
  thinkingLater: number[]
  /**
   * The key of the turn running when it was left; if that turn has ended on coming back and
   * `anchor` is not `null`, it is added to `thinkingLater` (PRD-18 decision 3, PRD-14 decision 5).
   */
  runningTurnAtLeave: number | null
}

/** How many ended conversations are kept. */
const KEEP_ENDED = 20
/** How many conversations are read at the same time. */
const MAX_READS = 2

/** A read of one conversation, from being queued until its answer is in place. */
interface Reading {
  /** The request was sent (and its slot taken); events of the session wait in `early`. */
  sent: boolean
  /** Asked for again after the request was sent: the newest `seq` known then. */
  needSeq: number | null
  /** Made void by a resync: its answer is thrown away and the conversation read again. */
  voided: boolean
  /** The session's events received since the request was sent. */
  early: SessionEvent[]
  /** Those waiting on it: `true` once new content is in place, `false` if it failed. */
  waiters: ((ok: boolean) => void)[]
}

// By `keyOf`: a machine and an id.
type Key = string
const keyOf = (m: MachineId, id: string): Key => `${m}/${id}`

const entries = new Map<Key, CachedConversation>()
const readings = new Map<Key, Reading>()
// The keys waiting for a slot; the one shown first.
let queue: Key[] = []
// How many requests are out.
let active = 0
let pumping = false
// The conversations shown now (opened and not released yet); never dropped.
const displayed = new Set<Key>()
// When each was last shown, by a counter (not the clock: two in one millisecond would tie).
const shownAt = new Map<Key, number>()
let shownCount = 0
// How the window looked for conversations not in the cache yet (a tab from another window).
const uiToCome = new Map<Key, ConversationUi>()
// Those waiting for a conversation not to be shown any more.
const leaving = new Map<Key, (() => void)[]>()
// Bumped on reset: an answer to a request sent before is dropped, slot and all.
let generation = 0
// The newest `seq` of any session event received, by machine.
const latestSeq = new Map<MachineId, number>()
// Where the event subscriptions and the watch of the list live; `null` until started.
let scope: EffectScope | null = null
// The live sessions on the lists when they were last looked at.
let lastLive = new Set<Key>()
// The conversations open as tabs (PRD-37): never dropped to keep the ended ones at 20. Not
// forgotten on reset: the tabs stay across a lock, and the tab store sets it again whenever they
// change.
let kept = new Set<Key>()

/**
 * For the conversation window only: this one is to be shown. Without an entry, makes one and
 * starts reading it (status 'loading') ahead of every other read waiting; an entry that 'failed'
 * is read again. Counts as shown (a shown one is never dropped). The same id gives the same
 * object.
 */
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
  // A read queued already (to load ahead, or to read again) goes first too.
  if (queue.includes(key)) queue = [key, ...queue.filter((q) => q !== key)]
  return entry
}

/**
 * For the conversation window only: the entry of conversation `id` of machine `m` when the cache
 * holds one, without reading it (for a machine that cannot be read now).
 */
export function peekConversation(id: string, m: MachineId = 'local'): CachedConversation | null {
  return entries.get(keyOf(m, id)) ?? null
}

/**
 * For the conversation window only: this one is no longer shown (left, or unmounted). An entry
 * whose `view` is `unavailable` is dropped now.
 */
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

/**
 * Settles once the conversation window left this one and stored how it looked; at once when it is
 * not shown.
 */
export function conversationLeft(id: string, m: MachineId = 'local'): Promise<void> {
  const key = keyOf(m, id)
  if (!displayed.has(key)) return Promise.resolve()
  return new Promise((resolve) => leaving.set(key, [...(leaving.get(key) ?? []), resolve]))
}

/** The next time this one is shown, it looks as `ui` says; also when it is not in the cache yet. */
export function rememberUi(id: string, m: MachineId, ui: ConversationUi): void {
  const key = keyOf(m, id)
  const entry = entries.get(key)
  if (entry) entry.ui = ui
  else uiToCome.set(key, ui)
}

/**
 * Its first screen is drawn: it counts as seen, for which ended ones are kept. Not called for
 * those passed through quickly.
 */
export function markShown(id: string, m: MachineId = 'local'): void {
  const key = keyOf(m, id)
  if (entries.has(key)) shownAt.set(key, ++shownCount)
  evict()
}

/**
 * Reads it again in the background: `view` stays until the new one arrives. Resolves `true`
 * once the new content is in place, `false` if the read failed or the entry is gone. Never
 * rejects.
 */
export function refreshConversation(id: string, m: MachineId = 'local'): Promise<boolean> {
  return refreshKey(keyOf(m, id))
}

function refreshKey(key: Key): Promise<boolean> {
  const entry = entries.get(key)
  if (!entry) return Promise.resolve(false)
  return new Promise((resolve) => {
    const r = readings.get(key)
    if (r) {
      // Asked after the request went out: its answer counts only if it is new enough.
      if (r.sent) r.needSeq = Math.max(r.needSeq ?? 0, latestSeq.get(entry.machine) ?? 0)
      r.waiters.push(resolve)
      return
    }
    ask(key, false).waiters.push(resolve)
  })
}

/** The conversations open as tabs, in place of those given before. */
export function setKeptConversations(list: readonly { machine: MachineId; id: string }[]): void {
  kept = new Set(list.map((c) => keyOf(c.machine, c.id)))
  evict()
}

/** Starts loading ahead and following the events; does nothing when started already. */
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

/** On signing out: forgets every entry and every read. */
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

/** Queues a read of `key` (`first`: ahead of the others), unless one is queued or out already. */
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

/** Whether reading it has to wait: it is being resumed. */
function held(key: Key): boolean {
  const entry = entries.get(key)
  return entry !== undefined && resumeState(entry.machine, entry.id).resuming
}

/**
 * Sends what is queued and not held while a slot is free, in the next microtask: asks in the same
 * tick only wait on the same read.
 */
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

/** Sends the request of `r`. Only the one shown without content yet may show "Can't reach". */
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

/**
 * Sends `r` once more: its answer was no use. It keeps its slot, unless the conversation is being
 * resumed by now: then it goes back to wait, ahead of the others.
 */
function sendAgain(key: Key, r: Reading) {
  if (!held(key)) return send(key, r)
  r.sent = false
  active--
  queue = [key, ...queue]
  pump()
}

/** Whether `r` is still the read of an entry (not dropped since). */
function current(key: Key, r: Reading): CachedConversation | null {
  return readings.get(key) === r ? (entries.get(key) ?? null) : null
}

/** Ends `r`: its slot is free, and those waiting learn `ok`. */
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
    // Sent before a resync: it may be older than what was missed. The events keep waiting.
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
  // The history may hold a newer title and time than the list.
  replaceSessionFrom(answer.session, answer.seq, entry.machine)
  registerTabSeq(entry.id, answer.seq, entry.machine)
  if (r.needSeq !== null && seq < r.needSeq) {
    // Asked for again meanwhile, and this answer is older than what was known then.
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
    // Removed in another window: off the list, and out of the cache.
    removeSessions([entry.id], entry.machine)
    drop(key)
    return finish(key, r, false)
  }
  if (quiet && e instanceof Unreachable && displayed.has(key) && entry.view === null) {
    // It became the one shown without content while it was read: try once more, loudly.
    r.voided = false
    return sendAgain(key, r)
  }
  r.voided = false
  if (entry.view === null) entry.status = 'failed'
  finish(key, r, false)
}

/** Forgets an entry: out of the queue, and those waiting on it learn `false`. */
function drop(key: Key) {
  entries.delete(key)
  queue = queue.filter((q) => q !== key)
  left(key)
  shownAt.delete(key)
  const r = readings.get(key)
  if (!r) return
  readings.delete(key)
  // A request that is out frees its slot when its answer comes.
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

/** A removed machine's conversations are gone with it. */
function onMachine(e: MachineEvent) {
  if (e.type !== 'machine.removed' || e.id === null) return
  for (const [key, entry] of [...entries]) if (entry.machine === e.id) drop(key)
  latestSeq.delete(e.id)
}

/**
 * The sessions on the lists that are not ended (running or waiting), of this machine and of each
 * other machine that can be read now.
 */
function liveIds(): Set<Key> {
  const live = new Set<Key>()
  for (const m of machinesState.order) {
    const st = sessionsOf(m)
    if (st.offline || st.incompatible) continue
    for (const s of st.sessions ?? []) if (s.state !== 'ended') live.add(keyOf(m, s.id))
  }
  return live
}

/**
 * Loads every live session ahead: one not in the cache is read; one in it that has just become
 * live (an ended one resumed) is read again.
 */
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

/**
 * What was missed of machine `m` cannot be given: its live and shown ones are read again (a read
 * that is out may be older than what was missed: its answer is thrown away), and its other ended
 * ones are forgotten (they get no events, and a core that started again counts `seq` from the
 * start).
 */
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

/**
 * Keeps at most `KEEP_ENDED` ended ones (not live on the list, or not on it): drops those shown
 * least recently, the never shown first. Live ones, the ones shown now and the ones open as tabs
 * are never dropped, and those open as tabs do not count towards `KEEP_ENDED`.
 */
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
