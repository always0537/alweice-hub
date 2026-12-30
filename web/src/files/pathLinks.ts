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

export interface ConversationPaths {
  machine: MachineId
  cwd: string | null
}

export const conversationPathsKey: InjectionKey<ComputedRef<ConversationPaths>> =
  Symbol('conversationPaths')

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

export function pathCandidate(text: string): PathCandidate | null {
  const t = text.trim()
  if (t === '' || t.length > MAX_LENGTH || /[\r\n\t]/.test(t)) return null
  if (URL_START.test(t) || NOT_IN_NAMES.test(t)) return null
  let path = t
  let line: number | undefined
  const m = WITH_LINE.exec(t)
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

/** `null` for a network path: checking one would reach another computer. */
export function resolvePath(m: MachineId, cwd: string | null, path: string): string | null {
  if (UNC.test(path)) return null
  if (/^~(?:[\\/]|$)/.test(path)) return path
  if (isAbsolute(m, path)) return path
  if (cwd === null) return null
  const joined = joinPath(m, cwd, path)
  return UNC.test(joined) ? null : joined
}

const FILE_TOOLS = new Set(['read', 'edit', 'write'])

export function toolFilePath(tool: ToolItem): string | null {
  if (!tool.kind || !FILE_TOOLS.has(tool.kind)) return null
  if (tool.diff && typeof tool.input === 'string' && tool.input !== '') return null
  return tool.diff?.path || tool.target || null
}

type Waiter = { path: string; key: string; resolve: (item: StatItem | null) => void }

const known = new Map<string, StatItem>()
const pending = new Map<string, Promise<StatItem | null>>()
const queues = new Map<MachineId, Waiter[]>()
let generation = 0

async function flush(m: MachineId, waiters: Waiter[], gen: number): Promise<void> {
  if (queues.get(m) === waiters) queues.delete(m)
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

export function knownPath(m: MachineId, path: string): StatItem | null {
  return known.get(pathKey(m, path)) ?? null
}

export function linksOn(m: MachineId): boolean {
  return filesSupport(m) === 'ok'
}

/** An IntersectionObserver reports an element already on screen at once. */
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

export function resetPathLinks(): void {
  generation++
  known.clear()
  pending.clear()
  queues.clear()
}

let scope: EffectScope | null = null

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
