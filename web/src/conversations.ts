// The conversations this tab keeps (PRD-14): for each, the snapshot the core gave with the
// session's events applied since. Every live conversation is loaded ahead and follows the
// events; of the ended ones, the 20 shown last are kept. Each also holds how the conversation
// window looked when it was left, which this module stores but never reads. Kept in memory only,
// and forgotten on signing out.

import { effectScope, onScopeDispose, reactive, watch, type EffectScope } from 'vue'
import { ApiError, getItems, Unreachable, type ItemsView } from './api'
import { applyEvent } from './conversation'
import { onResync, onSessionEvent, type SessionEvent } from './events'
import { registerTabSeq, removeSessions, replaceSessionFrom, sessionsState } from './sessions'

/** A conversation in the cache. Reactive; the cache updates `view` in place. */
export interface CachedConversation {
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

const entries = new Map<string, CachedConversation>()
const readings = new Map<string, Reading>()
// The ids waiting for a slot; the one shown first.
let queue: string[] = []
// How many requests are out.
let active = 0
let pumping = false
// The conversations shown now (opened and not released yet); never dropped.
const displayed = new Set<string>()
// When each was last shown, by a counter (not the clock: two in one millisecond would tie).
const shownAt = new Map<string, number>()
let shownCount = 0
// Bumped on reset: an answer to a request sent before is dropped, slot and all.
let generation = 0
// The newest `seq` of any session event received.
let latestSeq = 0
// Where the event subscriptions and the watch of the list live; `null` until started.
let scope: EffectScope | null = null
// The live sessions on the list when it was last looked at.
let lastLive = new Set<string>()

/**
 * For the conversation window only: this one is to be shown. Without an entry, makes one and
 * starts reading it (status 'loading') ahead of every other read waiting; an entry that 'failed'
 * is read again. Counts as shown (a shown one is never dropped). The same id gives the same
 * object.
 */
export function openConversation(id: string): CachedConversation {
  displayed.add(id)
  let entry = entries.get(id)
  if (!entry) {
    entry = create(id)
    ask(id, true)
    evict()
  } else if (entry.status === 'failed') {
    entry.status = 'loading'
    ask(id, true)
  }
  // A read queued already (to load ahead, or to read again) goes first too.
  if (queue.includes(id)) queue = [id, ...queue.filter((q) => q !== id)]
  return entry
}

/**
 * For the conversation window only: this one is no longer shown (left, or unmounted). An entry
 * whose `view` is `unavailable` is dropped now.
 */
export function releaseConversation(id: string): void {
  displayed.delete(id)
  if (entries.get(id)?.view?.unavailable) drop(id)
  evict()
}

/**
 * Its first screen is drawn: it counts as seen, for which ended ones are kept. Not called for
 * those passed through quickly.
 */
export function markShown(id: string): void {
  if (entries.has(id)) shownAt.set(id, ++shownCount)
  evict()
}

/**
 * Reads it again in the background: `view` stays until the new one arrives. Resolves `true`
 * once the new content is in place, `false` if the read failed or the entry is gone. Never
 * rejects.
 */
export function refreshConversation(id: string): Promise<boolean> {
  if (!entries.has(id)) return Promise.resolve(false)
  return new Promise((resolve) => {
    const r = readings.get(id)
    if (r) {
      // Asked after the request went out: its answer counts only if it is new enough.
      if (r.sent) r.needSeq = Math.max(r.needSeq ?? 0, latestSeq)
      r.waiters.push(resolve)
      return
    }
    ask(id, false).waiters.push(resolve)
  })
}

/** Starts loading ahead and following the events; does nothing when started already. */
export function startConversationCache(): void {
  if (scope) return
  scope = effectScope(true)
  scope.run(() => {
    onScopeDispose(onSessionEvent(onEvent))
    onScopeDispose(onResync(onResyncEvent))
    watch(() => [...liveIds()], preload, { immediate: true })
  })
}

/** On signing out: forgets every entry and every read. */
export function resetConversationCache(): void {
  generation++
  scope?.stop()
  scope = null
  for (const id of [...entries.keys()]) drop(id)
  readings.clear()
  queue = []
  active = 0
  displayed.clear()
  shownAt.clear()
  shownCount = 0
  latestSeq = 0
  lastLive = new Set()
}

function create(id: string): CachedConversation {
  const entry: CachedConversation = reactive<CachedConversation>({
    id,
    status: 'loading',
    view: null,
    ui: null,
  })
  entries.set(id, entry)
  return entry
}

/** Queues a read of `id` (`first`: ahead of the others), unless one is queued or out already. */
function ask(id: string, first: boolean): Reading {
  let r = readings.get(id)
  if (!r) {
    r = { sent: false, needSeq: null, voided: false, early: [], waiters: [] }
    readings.set(id, r)
    queue = first ? [id, ...queue] : [...queue, id]
  }
  pump()
  return r
}

/**
 * Sends what is queued while a slot is free, in the next microtask: asks in the same tick only
 * wait on the same read.
 */
function pump() {
  if (pumping) return
  pumping = true
  queueMicrotask(() => {
    pumping = false
    while (active < MAX_READS && queue.length > 0) {
      const id = queue.shift()!
      const r = readings.get(id)
      if (!r || r.sent || !entries.has(id)) continue
      active++
      r.sent = true
      send(id, r)
    }
  })
}

/** Sends the request of `r`. Only the one shown without content yet may show "Can't reach". */
function send(id: string, r: Reading) {
  const entry = entries.get(id)!
  const quiet = !(displayed.has(id) && entry.view === null)
  const mine = generation
  getItems(id, { quiet }).then(
    (answer) => {
      if (mine === generation) landed(id, r, answer)
    },
    (e: unknown) => {
      if (mine === generation) failed(id, r, e, quiet)
    },
  )
}

/** Whether `r` is still the read of an entry (not dropped since). */
function current(id: string, r: Reading): CachedConversation | null {
  return readings.get(id) === r ? (entries.get(id) ?? null) : null
}

/** Ends `r`: its slot is free, and those waiting learn `ok`. */
function finish(id: string, r: Reading, ok: boolean) {
  if (readings.get(id) === r) readings.delete(id)
  active--
  pump()
  for (const resolve of r.waiters.splice(0)) resolve(ok)
}

function landed(id: string, r: Reading, answer: ItemsView) {
  const entry = current(id, r)
  if (!entry) return finish(id, r, false)
  if (r.voided) {
    // Sent before a resync: it may be older than what was missed. The events keep waiting.
    r.voided = false
    r.needSeq = null
    return send(id, r)
  }
  const seq = answer.seq
  let again = false
  for (const e of r.early) {
    if (e.seq > seq && applyEvent(answer, e) === 'read-again') again = true
  }
  entry.view = answer
  entry.status = 'ready'
  // The history may hold a newer title and time than the list.
  replaceSessionFrom(answer.session, answer.seq)
  registerTabSeq(id, answer.seq)
  if (r.needSeq !== null && seq < r.needSeq) {
    // Asked for again meanwhile, and this answer is older than what was known then.
    r.needSeq = null
    r.early = []
    return send(id, r)
  }
  finish(id, r, true)
  if (again) void refreshConversation(id)
}

function failed(id: string, r: Reading, e: unknown, quiet: boolean) {
  const entry = current(id, r)
  if (!entry) return finish(id, r, false)
  if (e instanceof ApiError && e.status === 404) {
    // Removed in another window: off the list, and out of the cache.
    removeSessions([id])
    drop(id)
    return finish(id, r, false)
  }
  if (quiet && e instanceof Unreachable && displayed.has(id) && entry.view === null) {
    // It became the one shown without content while it was read: try once more, loudly.
    r.voided = false
    return send(id, r)
  }
  r.voided = false
  if (entry.view === null) entry.status = 'failed'
  finish(id, r, false)
}

/** Forgets an entry: out of the queue, and those waiting on it learn `false`. */
function drop(id: string) {
  entries.delete(id)
  queue = queue.filter((q) => q !== id)
  displayed.delete(id)
  shownAt.delete(id)
  const r = readings.get(id)
  if (!r) return
  readings.delete(id)
  // A request that is out frees its slot when its answer comes.
  for (const resolve of r.waiters.splice(0)) resolve(false)
}

function onEvent(e: SessionEvent) {
  if (e.machine !== 'local') return
  latestSeq = Math.max(latestSeq, e.seq)
  const entry = entries.get(e.session)
  if (!entry) return
  if (e.type === 'session.removed') return drop(e.session)
  const r = readings.get(e.session)
  if (r?.sent) r.early.push(e)
  const view = entry.view
  if (view === null || e.seq <= view.seq) return
  if (applyEvent(view, e) === 'read-again') void refreshConversation(e.session)
}

/** The sessions on the list that are not ended (running or waiting). */
function liveIds(): Set<string> {
  return new Set(
    (sessionsState.sessions ?? []).filter((s) => s.state !== 'ended').map((s) => s.id),
  )
}

/**
 * Loads every live session ahead: one not in the cache is read; one in it that has just become
 * live (an ended one resumed) is read again.
 */
function preload(ids: string[]) {
  const live = new Set(ids)
  for (const id of live) {
    if (!entries.has(id)) {
      create(id)
      ask(id, false)
    } else if (!lastLive.has(id)) {
      void refreshConversation(id)
    }
  }
  lastLive = live
  evict()
}

/**
 * What was missed cannot be given: the live and the shown ones are read again (a read that is out
 * may be older than what was missed: its answer is thrown away), and the other ended ones are
 * forgotten (they get no events, and a core that started again counts `seq` from the start).
 */
function onResyncEvent() {
  latestSeq = 0
  const live = liveIds()
  for (const id of [...entries.keys()]) {
    if (live.has(id) || displayed.has(id)) {
      const r = readings.get(id)
      if (r?.sent) {
        r.voided = true
        r.needSeq = null
      } else void refreshConversation(id)
    } else drop(id)
  }
}

/**
 * Keeps at most `KEEP_ENDED` ended ones (not live on the list, or not on it): drops those shown
 * least recently, the never shown first. Live ones and the ones shown now are never dropped.
 */
function evict() {
  const live = liveIds()
  const ended = [...entries.keys()].filter((id) => !live.has(id))
  const extra = ended.length - KEEP_ENDED
  if (extra <= 0) return
  ended
    .filter((id) => !displayed.has(id))
    .sort((a, b) => (shownAt.get(a) ?? 0) - (shownAt.get(b) ?? 0))
    .slice(0, extra)
    .forEach(drop)
}
