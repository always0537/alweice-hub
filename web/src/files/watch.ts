import { effectScope, watch } from 'vue'
import { ApiError, type MachineId, request } from '../api'
import { eventsState, onFilesChanged } from '../events'
import { filesSupport, statPaths, type StatItem, timeoutOf } from './api'
import { osOf, pathKey } from './path'

export type WatchChange =
  | { type: 'changed'; item: StatItem }
  | { type: 'offline' }
  | { type: 'online' }

export const RENEW_MS = 30_000
export const FALLBACK_MS = 2_000

interface Watcher {
  keys: Map<string, string>
  onChange: (c: WatchChange) => void
  every: boolean
  seen: Map<string, StatItem>
}

interface MachineWatch {
  m: MachineId
  watchers: Set<Watcher>
  paths: Map<string, { path: string; count: number }>
  lease: string | null
  fallback: Set<string>
  fallbackPaths: string[]
  up: boolean
  toldOffline: boolean
  subscribeQueued: boolean
  subscribing: boolean
  subscribeAgain: boolean
  subscribeAgainAll: boolean
  statting: boolean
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
      stop(mw)
      return
    }
    queueSubscribe(mw)
  }
}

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
  // Detached: a watch made while a component is set up would stop with that component.
  const scope = effectScope(true)
  scope.run(() => {
    watch(
      () => isUp(m),
      (up) => (up ? goUp(mw) : goDown(mw)),
    )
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

function reportOffline(mw: MachineWatch) {
  if (mw.m === 'local' || mw.toldOffline) return
  mw.toldOffline = true
  tellAll(mw, { type: 'offline' })
}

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
