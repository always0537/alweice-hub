// The folders the files panel's trees have read (PRD-37 C5), of any machine and shared by every
// file list (ADR-43-1), and a tree as the rows it shows. A folder is read a page at a time (I1,
// 2000 items): the next page is asked for as the tree scrolls to it, and a page whose folder
// changed meanwhile (another `mtime`) starts it over.
//
// Every request of a folder takes a number; an answer that is not the folder's latest, or comes
// once the folder was forgotten, is dropped, so an old answer never replaces what was asked for
// since.
import { markRaw, reactive, shallowReactive } from 'vue'
import { ApiError, Unreachable, type MachineId } from '../api'
import { listDir, type DirEntry, type DirPage, type Lock } from './api'
import type { PanelLocation } from './panel'
import { joinPath, movedPath, pathKey } from './path'

export type FolderState =
  | { status: 'loading' }
  | {
      status: 'ready'
      path: string
      parent: string | null
      roots: string[]
      entries: DirEntry[]
      total: number
      mtime: number
      loadingMore: boolean
      /** `inside`: nothing may be put in this folder; `null` too from an older remote Hub. */
      lock: 'inside' | null
      /** Why the folder itself may not be changed; `null` when it may. */
      selfLock: Lock | null
    }
  /** `retry`: a forward that timed out (`MACHINE_UNREACHABLE`), tried again only when asked. */
  | { status: 'error'; code: string; message: string; retry: boolean }

export type TreeRow =
  | {
      kind: 'entry'
      key: string
      path: string
      name: string
      dir: boolean
      hidden: boolean
      depth: number
      expanded: boolean
      /** Why the item may not be changed; `null` when it may (or an older remote Hub). */
      lock: Lock | null
      /** A folder's: `true` when nothing may be put in it; `undefined` for a file or an older Hub. */
      inside: boolean | undefined
    }
  | { kind: 'loading' | 'empty' | 'more'; key: string; folder: string; depth: number }
  | { kind: 'error'; key: string; folder: string; depth: number; message: string; retry: boolean }

type Ready = FolderState & { status: 'ready' }

/** The folders read, by `pathKey` of the path they were asked for. */
export const treeState = reactive({
  folders: new Map<string, FolderState>(),
})

/** Folder `path` of machine `m` as read; `undefined` when it is not. */
export function folderOf(m: MachineId, path: string): FolderState | undefined {
  return treeState.folders.get(pathKey(m, path))
}

const asked = new Map<string, number>()
let counter = 0

/**
 * Why the next page of a folder could not be read, for the very state it was asked from: the
 * tree shows it with Retry in place of the page, and any newer state of the folder forgets it.
 */
const moreFailed = shallowReactive(new Map<string, { state: FolderState; message: string }>())

/** A new number for folder `key`; its answers before this one are dropped. */
function ask(key: string): number {
  const n = ++counter
  asked.set(key, n)
  return n
}

const current = (key: string, n: number) => asked.get(key) === n

const readyOf = (page: DirPage, entries: DirEntry[]): Ready => ({
  status: 'ready',
  path: page.path,
  parent: page.parent,
  roots: page.roots,
  // Thousands of items, replaced whole, never changed in place: not made reactive one by one.
  entries: markRaw(entries),
  total: page.total,
  mtime: page.mtime,
  loadingMore: false,
  lock: page.lock ?? null,
  selfLock: page.selfLock ?? null,
})

/** Folder `path` of machine `m` from its first page; the page, or `null` when not read. */
export async function loadFolder(m: MachineId, path: string): Promise<DirPage | null> {
  const key = pathKey(m, path)
  const n = ask(key)
  treeState.folders.set(key, { status: 'loading' })
  try {
    const page = await listDir(m, path, 0)
    if (!current(key, n)) return null
    treeState.folders.set(key, readyOf(page, page.entries))
    return page
  } catch (e) {
    if (!current(key, n)) return null
    if (e instanceof ApiError) {
      treeState.folders.set(key, {
        status: 'error',
        code: e.code,
        message: e.message,
        retry: e.code === 'MACHINE_UNREACHABLE',
      })
    } else {
      // Can't reach this machine's core: the app says so, and the folder is read once it is back.
      asked.delete(key)
      treeState.folders.delete(key)
      if (!(e instanceof Unreachable)) console.error(e)
    }
    return null
  }
}

/**
 * The folder of machine `m` read as `from`, kept as `to` (the root's spelling once read, or the
 * folder renamed or moved in the Hub), not read again. A new spelling of the same path (a Windows
 * folder whose name changed only in case) keeps its key and takes the spelling its rows are made
 * from.
 */
export function rekeyFolder(m: MachineId, from: string, to: string): void {
  const a = pathKey(m, from)
  const b = pathKey(m, to)
  const state = treeState.folders.get(a)
  if (state === undefined) return
  if (a === b) {
    if (state.status === 'ready' && state.path !== to) treeState.folders.set(a, { ...state, path: to })
    return
  }
  if (treeState.folders.has(b)) return
  treeState.folders.delete(a)
  // Its rows are made from the path it holds.
  treeState.folders.set(b, state.status === 'ready' ? { ...state, path: to } : state)
  const n = asked.get(a)
  asked.delete(a)
  if (n !== undefined) asked.set(b, n)
}

/**
 * The folders read of machine `m` once `from` became `to` (renamed or moved in the Hub): those at
 * or in it are kept under their new paths.
 */
export function retargetFolders(m: MachineId, from: string, to: string): void {
  const ofMachine = pathKey(m, '')
  for (const [key, state] of [...treeState.folders]) {
    if (state.status !== 'ready' || !key.startsWith(ofMachine)) continue
    const path = movedPath(m, state.path, from, to)
    if (path !== null) rekeyFolder(m, state.path, path)
  }
}

/** The next page of folder `path` of machine `m`, when there is one and it is not on its way. */
export async function loadMore(m: MachineId, path: string): Promise<void> {
  const key = pathKey(m, path)
  const state = treeState.folders.get(key)
  if (state?.status !== 'ready') return
  if (state.loadingMore || state.entries.length >= state.total) return
  const n = ask(key)
  treeState.folders.set(key, { ...state, loadingMore: true })
  try {
    const page = await listDir(m, path, state.entries.length)
    if (!current(key, n)) return
    if (page.mtime === state.mtime) {
      treeState.folders.set(key, readyOf(page, [...state.entries, ...page.entries]))
      return
    }
    // Changed since the first page: the pages no longer fit together.
    const first = await listDir(m, path, 0)
    if (!current(key, n)) return
    treeState.folders.set(key, readyOf(first, first.entries))
  } catch (e) {
    // Kept as it was, the very same state: the tree asks again only for a folder read anew, not
    // over and over for one that fails. Can't reach the core: the app says so.
    if (!current(key, n)) return
    treeState.folders.set(key, state)
    if (e instanceof ApiError) moreFailed.set(key, { state, message: e.message })
    else if (!(e instanceof Unreachable)) console.error(e)
  }
}

/**
 * Reads folder `path` of machine `m` again, as many items as it showed, and shows it once all of
 * them are back. Not ready yet: read from the start. A machine that cannot be reached keeps it as
 * it was.
 */
export function refreshFolder(m: MachineId, path: string): Promise<void> {
  const key = pathKey(m, path)
  const state = treeState.folders.get(key)
  if (state?.status !== 'ready') {
    return loadFolder(m, path).then(() => {})
  }
  // Already on its way (a machine back says so twice: its state, and the watch): that one.
  const running = refreshing.get(key)
  if (running && current(key, running.n)) return running.done
  const n = ask(key)
  const done = readAgain(m, path, key, n, state).finally(() => {
    if (refreshing.get(key)?.n === n) refreshing.delete(key)
  })
  refreshing.set(key, { n, done })
  return done
}

const refreshing = new Map<string, { n: number; done: Promise<void> }>()

async function readAgain(
  m: MachineId,
  path: string,
  key: string,
  n: number,
  state: Ready,
): Promise<void> {
  const want = state.entries.length
  try {
    let again = true
    for (;;) {
      const first = await listDir(m, path, 0)
      if (!current(key, n)) return
      const entries = [...first.entries]
      let changed = false
      while (entries.length < Math.min(want, first.total)) {
        const page = await listDir(m, path, entries.length)
        if (!current(key, n)) return
        if (page.mtime !== first.mtime) {
          changed = true
          break
        }
        if (page.entries.length === 0) break
        entries.push(...page.entries)
      }
      if (changed && again) {
        again = false
        continue
      }
      treeState.folders.set(key, readyOf(first, entries))
      return
    }
  } catch (e) {
    if (!current(key, n)) return
    if (!(e instanceof ApiError)) {
      if (!(e instanceof Unreachable)) console.error(e)
      return
    }
    if (MACHINE_CODES.has(e.code)) return
    treeState.folders.set(key, {
      status: 'error',
      code: e.code,
      message: e.message,
      retry: false,
    })
  }
}

/** What the machine's state says, not the folder: the panel shows those itself. */
export const MACHINE_CODES = new Set([
  'MACHINE_OFFLINE',
  'MACHINE_INCOMPATIBLE',
  'MACHINE_UNREACHABLE',
  'NOT_FOUND',
])

/** The tree at `loc` as rows, from the root down through every open folder. */
export function rowsOf(loc: PanelLocation): TreeRow[] {
  const m = loc.machine
  const open = new Set(loc.expanded.map((e) => pathKey(m, e)))
  const rows: TreeRow[] = []
  const walk = (folder: string, key: string, depth: number) => {
    const state = treeState.folders.get(key)
    if (state === undefined || state.status === 'loading') {
      rows.push({ kind: 'loading', key: `loading:${key}`, folder, depth })
      return
    }
    if (state.status === 'error') {
      rows.push({
        kind: 'error',
        key: `error:${key}`,
        folder,
        depth,
        message: state.message,
        retry: state.retry,
      })
      return
    }
    if (state.total === 0 && state.entries.length === 0) {
      rows.push({ kind: 'empty', key: `empty:${key}`, folder, depth })
      return
    }
    for (const entry of state.entries) {
      const path = joinPath(m, state.path, entry.name)
      const childKey = pathKey(m, path)
      const dir = entry.kind === 'dir'
      const expanded = dir && open.has(childKey)
      rows.push({
        kind: 'entry',
        key: childKey,
        path,
        name: entry.name,
        dir,
        hidden: entry.hidden,
        depth,
        expanded,
        lock: entry.lock ?? null,
        inside: dir ? entry.inside : undefined,
      })
      if (expanded) walk(path, childKey, depth + 1)
    }
    if (state.entries.length < state.total) {
      const failed = moreFailed.get(key)
      if (failed?.state === state) {
        rows.push({
          kind: 'error',
          key: `more:${key}`,
          folder,
          depth,
          message: failed.message,
          retry: true,
        })
      } else {
        rows.push({ kind: 'more', key: `more:${key}`, folder, depth })
      }
    }
  }
  walk(loc.root, pathKey(m, loc.root), 0)
  return rows
}

/** Forgets every folder but the roots and the open ones of `locations`. */
export function dropFoldersOutside(locations: PanelLocation[]): void {
  const keep = new Set(
    locations.flatMap((loc) => [loc.root, ...loc.expanded].map((p) => pathKey(loc.machine, p))),
  )
  for (const key of [...treeState.folders.keys()]) {
    if (keep.has(key)) continue
    treeState.folders.delete(key)
    asked.delete(key)
    moreFailed.delete(key)
  }
}

/** Forgets every folder; answers on their way are dropped (locking, signing out, tests). */
export function resetTree(): void {
  treeState.folders.clear()
  asked.clear()
  refreshing.clear()
  moreFailed.clear()
}
