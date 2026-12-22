// Watching what paths are on a machine (PRD-37 I16): the file tree and the file tabs hear when a
// path they show changed. Every watcher of one machine shares one lease on that machine's core,
// renewed every 30 seconds, also while the page is hidden (a background tab stays up to date);
// signing out, locking or closing the page stops renewing and the lease runs out by itself.
//
// An event only says a path may have changed: what counts is a stat of it (I2), compared with
// the last one, so repeated or late events do no harm. Every 30 seconds all paths are stat'ed
// anyway (events missed while the socket was down), and the paths the core could not watch are
// stat'ed every 2 seconds. One machine has at most one stat on the way: a network drive that
// takes seconds to answer gets the paths asked for meanwhile in the next one.
//
// Another machine going offline tells every watcher; once it is back, the lease is asked for
// again, the watchers hear `online` and then a stat of every path. This machine's core is not
// reported offline (the app shows "Reconnecting…" itself): the event socket coming back asks
// for the lease and stats every path again.
import { effectScope, watch } from 'vue'
import { ApiError, type MachineId, request } from '../api'
import { eventsState, onFilesChanged } from '../events'
import { filesSupport, statPaths, type StatItem, timeoutOf } from './api'
import { osOf, pathKey } from './path'

export type WatchChange =
  /**
   * The first stat of each path (where it starts from); after that, only when it changed, or each
   * one for a watcher of `every`.
   */
  | { type: 'changed'; item: StatItem }
  /** The machine went offline (or a request said it is offline or cannot be reached). */
  | { type: 'offline' }
  /** It is back and the lease renewed; comes before the `changed` of that stat. */
  | { type: 'online' }

/** How often the lease is renewed and every path stat'ed. */
export const RENEW_MS = 30_000
/** How often the paths the core could not watch are stat'ed. */
export const FALLBACK_MS = 2_000

interface Watcher {
  keys: Map<string, string>
  onChange: (c: WatchChange) => void
  every: boolean
  /** The last stat it was told of, by path key. */
  seen: Map<string, StatItem>
}

interface MachineWatch {
  m: MachineId
  watchers: Set<Watcher>
  /** Every path watched, by key: its spelling and how many watchers want it. */
  paths: Map<string, { path: string; count: number }>
  lease: string | null
  fallback: Set<string>
  /** The paths the core could not watch, as it spelled them (`fallback` holds their keys). */
  fallbackPaths: string[]
  /** Whether requests may go out (connected); when not, nothing is sent. */
  up: boolean
  /** Whether the watchers were told `offline` and not yet `online`. */
  toldOffline: boolean
  subscribeQueued: boolean
  subscribing: boolean
  /** Asked for again while a subscription was on the way: send it again after it. */
  subscribeAgain: boolean
  /** Whether one of those asks wanted every path stat'ed (the machine came back). */
  subscribeAgainAll: boolean
  statting: boolean
  /** The paths to stat once the stat on the way is back. */
  pending: Set<string>
  renewTimer?: ReturnType<typeof setInterval>
  fallbackTimer?: ReturnType<typeof setInterval>
  stopFollowing: () => void
}

const machines = new Map<MachineId, MachineWatch>()
let stopEvents: (() => void) | null = null

function isUp(m: MachineId): boolean {
  if (m === 'local') return !eventsState.reconnecting
  return filesSupport(m) === 'ok'
}

const isOffline = (e: unknown) =>
  e instanceof ApiError && (e.code === 'MACHINE_OFFLINE' || e.code === 'MACHINE_UNREACHABLE')

function tell(w: Watcher, c: WatchChange) {
  try {
    w.onChange(c)
  } catch (e) {
    console.error(e)
  }
}

function tellAll(mw: MachineWatch, c: WatchChange) {
  for (const w of [...mw.watchers]) tell(w, c)
}

const live = (mw: MachineWatch) => machines.get(mw.m) === mw

/**
 * Watches `paths` on machine `m`: `onChange` hears the first stat of each, every change of one
 * (`mtime`, `size` or `kind`), and the machine going offline and coming back. Returns how to
 * stop. Nothing happens for a machine whose Hub has no file routes.
 *
 * `every`: also hears the stats that say the same as the last one, for a caller that learns of
 * changes elsewhere too: the path may be back to what was said here last.
 */
export function watchStat(
  m: MachineId,
  paths: string[],
  onChange: (c: WatchChange) => void,
  { every = false } = {},
): () => void {
  if (filesSupport(m) === 'outdated') return () => {}
  const mw = machines.get(m) ?? start(m)
  const w: Watcher = { keys: new Map(), onChange, every, seen: new Map() }
  for (const path of paths) w.keys.set(pathKey(m, path), path)
  mw.watchers.add(w)
  for (const [key, path] of w.keys) {
    const p = mw.paths.get(key)
    if (p) p.count++
    else mw.paths.set(key, { path, count: 1 })
  }
  if (mw.toldOffline) tell(w, { type: 'offline' })
  queueSubscribe(mw)
  let stopped = false
  return () => {
    if (stopped || !live(mw)) return
    stopped = true
    mw.watchers.delete(w)
    for (const key of w.keys.keys()) {
      const p = mw.paths.get(key)
      if (p && --p.count === 0) mw.paths.delete(key)
    }
    if (mw.paths.size === 0) {
      // Not sent as an empty list: the lease runs out by itself.
      stop(mw)
      return
    }
    queueSubscribe(mw)
  }
}

/** Forgets every watch and stops every timer, sending nothing (signing out, locking). */
export function resetWatches(): void {
  for (const mw of [...machines.values()]) stop(mw)
  stopEvents?.()
  stopEvents = null
}

function start(m: MachineId): MachineWatch {
  const mw: MachineWatch = {
    m,
    watchers: new Set(),
    paths: new Map(),
    lease: null,
    fallback: new Set(),
    fallbackPaths: [],
    up: isUp(m),
    toldOffline: false,
    subscribeQueued: false,
    subscribing: false,
    subscribeAgain: false,
    subscribeAgainAll: false,
    statting: false,
    pending: new Set(),
    stopFollowing: () => {},
  }
  if (!mw.up && m !== 'local') mw.toldOffline = true
  // Not in the scope of the view that watched first: others go on when that one is gone.
  const scope = effectScope(true)
  scope.run(() => {
    watch(
      () => isUp(m),
      (up) => (up ? goUp(mw) : goDown(mw)),
    )
    // Synchronous: an event that comes right after the OS is known must find the new keys.
    watch(
      () => osOf(m),
      () => rekey(mw),
      { flush: 'sync' },
    )
  })
  mw.stopFollowing = () => scope.stop()
  machines.set(m, mw)
  stopEvents ??= onFilesChanged((e) => {
    const target = machines.get(e.machine)
    if (!target?.up) return
    const keys = e.paths.map((p) => pathKey(e.machine, p)).filter((k) => target.paths.has(k))
    if (keys.length > 0) check(target, keys)
  })
  return mw
}

/**
 * Works every key out again: a path's key depends on the machine's OS, which may become known
 * (or change) after the path was first watched. Paths that now share a key become one.
 */
function rekey(mw: MachineWatch) {
  if (!live(mw)) return
  const moved = new Map<string, string>()
  const paths = new Map<string, { path: string; count: number }>()
  for (const w of mw.watchers) {
    const keys = new Map<string, string>()
    const seen = new Map<string, StatItem>()
    for (const [old, path] of w.keys) {
      const key = pathKey(mw.m, path)
      moved.set(old, key)
      keys.set(key, path)
      const item = w.seen.get(old)
      if (item) seen.set(key, item)
    }
    w.keys = keys
    w.seen = seen
    for (const [key, path] of keys) {
      const p = paths.get(key)
      if (p) p.count++
      else paths.set(key, { path, count: 1 })
    }
  }
  mw.paths = paths
  mw.fallback = new Set(mw.fallbackPaths.map((p) => pathKey(mw.m, p)))
  mw.pending = new Set([...mw.pending].map((k) => moved.get(k) ?? k))
}

function stop(mw: MachineWatch) {
  stopTimers(mw)
  mw.stopFollowing()
  if (live(mw)) machines.delete(mw.m)
}

function stopTimers(mw: MachineWatch) {
  clearInterval(mw.renewTimer)
  clearInterval(mw.fallbackTimer)
  mw.renewTimer = undefined
  mw.fallbackTimer = undefined
}

function goDown(mw: MachineWatch) {
  if (!live(mw)) return
  mw.up = false
  stopTimers(mw)
  mw.pending.clear()
  if (mw.m !== 'local' && !mw.toldOffline) {
    mw.toldOffline = true
    tellAll(mw, { type: 'offline' })
  }
}

function goUp(mw: MachineWatch) {
  if (!live(mw)) return
  mw.up = true
  void subscribe(mw, true)
}

function queueSubscribe(mw: MachineWatch) {
  if (mw.subscribeQueued) return
  mw.subscribeQueued = true
  void Promise.resolve().then(() => {
    mw.subscribeQueued = false
    if (live(mw) && mw.up) void subscribe(mw, false)
  })
}

function keepRenewing(mw: MachineWatch) {
  mw.renewTimer ??= setInterval(() => {
    void subscribe(mw, false)
    check(mw, [...mw.paths.keys()])
  }, RENEW_MS)
}

/**
 * Asks for the lease with every path (renewing it). `all`: every path is stat'ed after it (the
 * machine came back); otherwise only those a watcher has no stat of yet.
 */
async function subscribe(mw: MachineWatch, all: boolean) {
  if (!live(mw) || !mw.up) return
  if (mw.subscribing) {
    mw.subscribeAgain = true
    mw.subscribeAgainAll ||= all
    return
  }
  mw.subscribing = true
  keepRenewing(mw)
  const paths = [...mw.paths.values()].map((p) => p.path)
  const body: { paths: string[]; lease?: string } = { paths }
  if (mw.lease !== null) body.lease = mw.lease
  let ok = false
  try {
    const res = await request('POST', '/api/files/watch', body, timeoutOf(mw.m), {
      quiet: true,
      machine: mw.m,
    })
    const answer = (await res.json()) as { lease: string; fallback: string[] }
    if (live(mw) && mw.up) {
      mw.lease = answer.lease
      mw.fallbackPaths = answer.fallback
      mw.fallback = new Set(answer.fallback.map((p) => pathKey(mw.m, p)))
      ok = true
    }
  } catch (e) {
    if (live(mw) && isOffline(e)) reportOffline(mw)
  } finally {
    mw.subscribing = false
  }
  if (!live(mw) || !mw.up) return
  if (ok) {
    pollFallback(mw)
    let everything = all
    if (mw.toldOffline) {
      mw.toldOffline = false
      everything = true
      tellAll(mw, { type: 'online' })
    }
    const keys = [...mw.paths.keys()].filter(
      (k) => everything || [...mw.watchers].some((w) => w.keys.has(k) && !w.seen.has(k)),
    )
    if (keys.length > 0) check(mw, keys)
  }
  if (mw.subscribeAgain) {
    const again = mw.subscribeAgainAll
    mw.subscribeAgain = false
    mw.subscribeAgainAll = false
    void subscribe(mw, again)
  }
}

function pollFallback(mw: MachineWatch) {
  const any = [...mw.fallback].some((k) => mw.paths.has(k))
  if (!any) {
    clearInterval(mw.fallbackTimer)
    mw.fallbackTimer = undefined
    return
  }
  mw.fallbackTimer ??= setInterval(() => {
    const keys = [...mw.fallback].filter((k) => mw.paths.has(k))
    if (keys.length > 0) check(mw, keys)
  }, FALLBACK_MS)
}

/** A request said the machine is offline: the watchers hear it; renewing goes on trying. */
function reportOffline(mw: MachineWatch) {
  if (mw.m === 'local' || mw.toldOffline) return
  mw.toldOffline = true
  tellAll(mw, { type: 'offline' })
}

/** Stats the paths of `keys`, or keeps them for after the stat on the way. */
function check(mw: MachineWatch, keys: string[]) {
  if (!live(mw) || !mw.up) return
  for (const k of keys) mw.pending.add(k)
  if (mw.statting) return
  const asked = [...mw.pending].filter((k) => mw.paths.has(k))
  mw.pending.clear()
  if (asked.length === 0) return
  mw.statting = true
  void statThen(mw, asked)
}

async function statThen(mw: MachineWatch, keys: string[]) {
  const paths = keys.map((k) => mw.paths.get(k)!.path)
  let items: StatItem[] | null = null
  try {
    items = await statPaths(mw.m, paths, { quiet: true })
  } catch (e) {
    if (live(mw) && isOffline(e)) reportOffline(mw)
  } finally {
    mw.statting = false
  }
  if (!live(mw) || !mw.up) return
  if (items !== null && !mw.toldOffline) {
    // Keyed again: the keys may have been worked out anew while the stat was on its way.
    for (const [i, path] of paths.entries()) {
      const item = items[i]
      if (item) compare(mw, pathKey(mw.m, path), item)
    }
  }
  if (mw.pending.size > 0) check(mw, [])
}

const same = (a: StatItem, b: StatItem) =>
  a.kind === b.kind && a.mtime === b.mtime && a.size === b.size

function compare(mw: MachineWatch, key: string, item: StatItem) {
  for (const w of [...mw.watchers]) {
    if (!w.keys.has(key) || !mw.watchers.has(w)) continue
    const last = w.seen.get(key)
    if (!w.every && last && same(last, item)) continue
    w.seen.set(key, item)
    tell(w, { type: 'changed', item })
  }
}
