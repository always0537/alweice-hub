// What each open file tab knows (PRD-37 C6), kept apart from its view: the view is mounted again
// each time its tab is gone back to, and a large file already read must not be read again. Only
// in memory (PRD-37 decision 41: once the page loads again, nothing of a file is left); a tab
// closed forgets its file, and locking or signing out forgets every file.
//
// sessions.ts does not import this module (it would import back): `startFileTabs` follows the
// lock and the sign-in itself.
import { effectScope, markRaw, reactive, watch, type EffectScope } from 'vue'
import type { MachineId } from '../api'
import { lockState } from '../lock'
import { session } from '../session'
import { tabs } from '../workspace/tabs'
import type { readChunk } from './api'
import { movedPath, pathKey } from './path'
import type { TextDoc } from './textDoc'
import type { ViewerKind } from './viewers'

export type ChunkResult = Awaited<ReturnType<typeof readChunk>>

export type FileTabStatus =
  | 'loading'
  | 'ready'
  | 'empty'
  /** Not found when read, before this page saw anything of it. */
  | 'missing'
  /** `NOT_A_FILE`, and `FILE_UNREADABLE` or `DIR_NOT_ABSOLUTE`: the core's message shows. */
  | 'not-file'
  | 'unreadable'
  /** Anything else that went wrong: "Cannot read this file." and Retry. */
  | 'failed'
  | 'offline'
  | 'outdated'
  | 'incompatible'

/** Where the Markdown viewer was; its lines count from 1. */
export interface RenderedPlace {
  scroll: { line: number; offset: number } | null
  /** The `line` it last went to, so that coming back goes there only when it changed. */
  lineShown: number | null
}

/** What the Markdown viewer has read of the file, always whole, and the `version` it is of. */
export interface RenderedFile extends RenderedPlace {
  text: TextDoc | null
  version: number
}

export interface FileTabEntry {
  machine: MachineId
  path: string
  status: FileTabStatus
  message: string | null
  kind: ViewerKind | null
  /** The size and time of change the tab last knew of. */
  size: number
  mtime: number
  /** Whether it knew of any yet: a file being edited may never be read by the tab itself. */
  statted: boolean
  /** Goes up each time the file changed on disk; the viewer reloads. */
  version: number
  /** The `version` the text viewer's content is of: behind `version`, it reads the file again. */
  textVersion: number
  /** Not there any more since its content was shown. */
  gone: boolean
  /** The watch said the machine is offline and not yet that it is back. */
  watchOffline: boolean
  /** The first piece the tab read, for the text viewer to start from; then `null`. */
  first: ChunkResult | null
  /** What the text viewer has read of the file (not deeply reactive: `textRev` tells it changed). */
  text: TextDoc | null
  textRev: number
  /** Where the text viewer was: its top line (from 0) and how far into that line, in px. */
  scroll: { line: number; offset: number } | null
  /** The `line` the text viewer last went to, so that coming back goes there only when it changed. */
  lineShown: number | null
  /**
   * The Markdown viewer's own, made by it: the text viewer may show the same file in turn with it
   * (one too big to edit), read only in part and in an encoding of its own.
   */
  rendered: RenderedFile | null
  /** The encoding picked by the user; `null` for the one found. */
  encoding: string | null
  /** The number of the tab's last read of the first piece; an answer to an older one is dropped. */
  reading: number
}

const entries = new Map<string, FileTabEntry>()

/**
 * The entry kept under `key`. A path's key can change once the machine's OS is known (Windows
 * ignores case), which may come after its tab opened: an entry found under its old key moves.
 */
function find(key: string): FileTabEntry | undefined {
  const found = entries.get(key)
  if (found) return found
  for (const [old, e] of entries) {
    if (pathKey(e.machine, e.path) === key) {
      entries.delete(old)
      entries.set(key, e)
      return e
    }
  }
  return undefined
}

/** The state of the tab of file `path` on machine `m`, made when there is none. */
export function fileTabEntry(m: MachineId, path: string): FileTabEntry {
  const key = pathKey(m, path)
  let entry = find(key)
  if (!entry) {
    entry = reactive<FileTabEntry>({
      machine: m,
      path,
      status: 'loading',
      message: null,
      kind: null,
      size: 0,
      mtime: 0,
      statted: false,
      version: 0,
      textVersion: 0,
      gone: false,
      watchOffline: false,
      first: null,
      text: null,
      textRev: 0,
      scroll: null,
      lineShown: null,
      rendered: null,
      encoding: null,
      reading: 0,
    }) as FileTabEntry
    entries.set(key, entry)
  }
  return entry
}

/** Whether `entry` is still the one kept for its file (not dropped since). */
export function isKept(entry: FileTabEntry): boolean {
  return find(pathKey(entry.machine, entry.path)) === entry
}

/** Keeps `entry` for its file again, for a tab taken out and put back. */
export function putBackEntry(entry: FileTabEntry): void {
  const key = pathKey(entry.machine, entry.path)
  if (!find(key)) entries.set(key, entry)
}

/** Keeps `chunk` as the entry's first piece without making its bytes reactive. */
export function keepFirst(entry: FileTabEntry, chunk: ChunkResult | null): void {
  entry.first = chunk === null ? null : markRaw(chunk)
}

/** Makes `doc` what the text viewer shows, without making its lines reactive. */
export function keepText(entry: FileTabEntry, doc: TextDoc | null): void {
  entry.text = doc === null ? null : markRaw(doc)
  entry.textRev++
}

/**
 * Keeps what the tabs of `from` and everything in it on machine `m` know under the paths they
 * have once `from` became `to`: their tabs go on from it, without reading them again.
 */
export function retargetFileTabs(m: MachineId, from: string, to: string): void {
  for (const [key, e] of [...entries]) {
    if (e.machine !== m) continue
    const path = movedPath(m, e.path, from, to)
    if (path === null) continue
    entries.delete(key)
    e.path = path
    entries.set(pathKey(m, path), e)
  }
}

export function resetFileTabs(): void {
  entries.clear()
}

let scope: EffectScope | null = null

/**
 * Forgets a file once no tab shows it, and every file on locking or signing out. App calls it in
 * its setup, after `startTabs`.
 */
export function startFileTabs(): void {
  scope?.stop()
  scope = effectScope()
  scope.run(() => {
    watch(tabs, (list) => {
      const open = new Set(
        list.flatMap((t) => (t.kind === 'file' ? [pathKey(t.machine, t.path)] : [])),
      )
      for (const [key, e] of [...entries]) {
        if (!open.has(pathKey(e.machine, e.path))) entries.delete(key)
      }
    })
    watch(
      () => lockState.locked || !session.signedIn,
      (away) => {
        if (away) resetFileTabs()
      },
    )
  })
}
