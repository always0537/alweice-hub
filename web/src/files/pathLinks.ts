// File paths named in a conversation (PRD-37 C7): which inline code looks like a path, where it
// points on the conversation's machine, and whether something is there now. Only what is on
// screen is checked, in one request per machine per tick; what exists is remembered until the
// app locks or signs out. What is missing is not: a file may appear later, and is looked for
// again when the answer is shown again (each component keeps its own misses meanwhile).
import {
  computed,
  effectScope,
  inject,
  watch,
  type ComputedRef,
  type EffectScope,
  type InjectionKey,
} from 'vue'
import type { MachineId, ToolItem } from '../api'
import { lockState } from '../lock'
import { session } from '../session'
import { filesSupport, statPaths, type StatItem } from './api'
import { joinPath, osOf, pathKey } from './path'

/** The machine a conversation runs on and its working folder (`null` while not known). */
export interface ConversationPaths {
  machine: MachineId
  cwd: string | null
}

export const conversationPathsKey: InjectionKey<ComputedRef<ConversationPaths>> =
  Symbol('conversationPaths')

/** The conversation around the component; `null` outside one, where paths are never links. */
export function useConversationPaths(): ComputedRef<ConversationPaths> | null {
  return inject(conversationPathsKey, null)
}

export interface PathCandidate {
  path: string
  line?: number
}

const MAX_LENGTH = 1024
const URL_START = /^[a-z][a-z0-9+.-]+:\/\//i
const NOT_IN_NAMES = /[<>"|*?]/
const WITH_LINE = /^(.+?):(\d+)(?::\d+)?$/
const ABSOLUTE_START = /^(?:\/|~[\\/]|[A-Za-z]:[\\/])/
const FILE_NAME = /^[^\s\\/:]*\.[A-Za-z][A-Za-z0-9]{0,9}$/

/**
 * The path `text` names, with the line after it; `null` when it does not look like one: it needs
 * a separator or a file name with an extension. Spaces only count in an absolute path, since
 * `npm install foo/bar` is a command.
 */
export function pathCandidate(text: string): PathCandidate | null {
  const t = text.trim()
  if (t === '' || t.length > MAX_LENGTH || /[\r\n\t]/.test(t)) return null
  if (URL_START.test(t) || NOT_IN_NAMES.test(t)) return null
  let path = t
  let line: number | undefined
  const m = WITH_LINE.exec(t)
  // `C:12` is not the file `C` at line 12.
  if (m && !/^[A-Za-z]$/.test(m[1]!)) {
    path = m[1]!
    const n = Number(m[2])
    if (n > 0) line = n
  }
  const separated = /[\\/]/.test(path)
  if (/\s/.test(path) && !(separated && ABSOLUTE_START.test(path))) return null
  if (!separated && !FILE_NAME.test(path)) return null
  return line === undefined ? { path } : { path, line }
}

const UNC = /^[\\/]{2}/

function isAbsolute(m: MachineId, path: string): boolean {
  const os = osOf(m)
  const windows = /^[A-Za-z]:[\\/]/.test(path)
  const linux = path.startsWith('/')
  if (os === 'windows') return windows
  if (os === 'linux') return linux
  return windows || linux
}

/**
 * Where `path` points on machine `m` from the folder `cwd`; `null` for a network path (before or
 * after joining: checking one would reach another computer) and a relative path without a folder.
 * `~` paths stay as they are: the machine knows its home folder.
 */
export function resolvePath(m: MachineId, cwd: string | null, path: string): string | null {
  if (UNC.test(path)) return null
  if (/^~(?:[\\/]|$)/.test(path)) return path
  if (isAbsolute(m, path)) return path
  if (cwd === null) return null
  const joined = joinPath(m, cwd, path)
  return UNC.test(joined) ? null : joined
}

const FILE_TOOLS = new Set(['read', 'edit', 'write'])

/**
 * The one file a tool call reads or writes; `null` for any other call. A card that changed more
 * than one file has the first one's diff and the others in its input.
 */
export function toolFilePath(tool: ToolItem): string | null {
  if (!tool.kind || !FILE_TOOLS.has(tool.kind)) return null
  if (tool.diff && typeof tool.input === 'string' && tool.input !== '') return null
  return tool.diff?.path || tool.target || null
}

type Waiter = { path: string; key: string; resolve: (item: StatItem | null) => void }

/** What exists, by `pathKey`. */
const known = new Map<string, StatItem>()
/** The checks queued or on their way, by `pathKey`. */
const pending = new Map<string, Promise<StatItem | null>>()
/** Each machine's paths waiting for the next request. */
const queues = new Map<MachineId, Waiter[]>()
/** Bumped by a reset, so that an answer to a request made before it is dropped. */
let generation = 0

async function flush(m: MachineId, waiters: Waiter[], gen: number): Promise<void> {
  if (queues.get(m) === waiters) queues.delete(m)
  // Locked or signed out since these were asked for: nothing is sent.
  if (gen !== generation) {
    for (const w of waiters) w.resolve(null)
    return
  }
  let items: StatItem[] | null = null
  try {
    items = await statPaths(
      m,
      waiters.map((w) => w.path),
      { probe: true, quiet: true },
    )
  } catch {
    items = null
  }
  const current = gen === generation
  waiters.forEach((w, i) => {
    const item = items?.[i] ?? null
    if (current) {
      pending.delete(w.key)
      if (item && item.kind !== 'missing') known.set(w.key, item)
    }
    w.resolve(item)
  })
}

/**
 * What `path` is on machine `m` now; `null` when it could not be asked. Calls in the same tick
 * share one request per machine, and the same path shares one answer.
 */
export function checkPath(m: MachineId, path: string): Promise<StatItem | null> {
  const key = pathKey(m, path)
  const hit = known.get(key)
  if (hit) return Promise.resolve(hit)
  const waiting = pending.get(key)
  if (waiting) return waiting
  const promise = new Promise<StatItem | null>((resolve) => {
    let queue = queues.get(m)
    if (!queue) {
      const fresh: Waiter[] = []
      queue = fresh
      queues.set(m, fresh)
      const gen = generation
      queueMicrotask(() => void flush(m, fresh, gen))
    }
    queue.push({ path, key, resolve })
  })
  pending.set(key, promise)
  return promise
}

/** The file or folder `path` was found to be on machine `m`; `null` when not known to exist. */
export function knownPath(m: MachineId, path: string): StatItem | null {
  return known.get(pathKey(m, path)) ?? null
}

/** Whether paths on machine `m` can be links now (not offline, nor a Hub without file routes). */
export function linksOn(m: MachineId): boolean {
  return filesSupport(m) === 'ok'
}

/**
 * Calls an element's `onVisible` each time it comes on screen; one per component. `afterLeaving`:
 * not while it is on screen now, only once it left and came back (an observer reports an element
 * already on screen at once, so a check that failed would otherwise be tried again at once).
 */
export function visibilityWatcher(): {
  observe(el: Element, onVisible: () => void, opts?: { afterLeaving?: boolean }): void
  unobserve(el: Element): void
  stop(): void
} {
  let observer: IntersectionObserver | null = null
  let stopped = false
  const handlers = new Map<Element, { onVisible: () => void; armed: boolean }>()
  return {
    observe(el, onVisible, opts = {}) {
      if (stopped) return
      handlers.set(el, { onVisible, armed: !opts.afterLeaving })
      observer ??= new IntersectionObserver((entries) => {
        for (const e of entries) {
          const h = handlers.get(e.target)
          if (!h) continue
          if (!e.isIntersecting) h.armed = true
          else if (h.armed) h.onVisible()
        }
      })
      observer.observe(el)
    },
    unobserve(el) {
      handlers.delete(el)
      observer?.unobserve(el)
    },
    stop() {
      stopped = true
      handlers.clear()
      observer?.disconnect()
      observer = null
    },
  }
}

/** Forgets what exists and every check on its way. */
export function resetPathLinks(): void {
  generation++
  known.clear()
  pending.clear()
  queues.clear()
}

let scope: EffectScope | null = null

/** Forgets what exists on locking and signing out. App calls it in its setup. */
export function startPathLinks(): void {
  scope?.stop()
  scope = effectScope()
  scope.run(() => {
    const closed = computed(
      () => lockState.locked || (session.phase === 'ready' && !session.signedIn),
    )
    watch(closed, (now) => {
      if (now) resetPathLinks()
    })
  })
}
