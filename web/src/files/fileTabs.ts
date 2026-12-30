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
  | 'missing'
  | 'not-file'
  | 'unreadable'
  | 'failed'
  | 'offline'
  | 'outdated'
  | 'incompatible'

export interface RenderedPlace {
  scroll: { line: number; offset: number } | null
  lineShown: number | null
}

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
  size: number
  mtime: number
  statted: boolean
  version: number
  textVersion: number
  gone: boolean
  watchOffline: boolean
  first: ChunkResult | null
  text: TextDoc | null
  textRev: number
  scroll: { line: number; offset: number } | null
  lineShown: number | null
  rendered: RenderedFile | null
  encoding: string | null
  reading: number
}

const entries = new Map<string, FileTabEntry>()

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

export function isKept(entry: FileTabEntry): boolean {
  return find(pathKey(entry.machine, entry.path)) === entry
}

export function putBackEntry(entry: FileTabEntry): void {
  const key = pathKey(entry.machine, entry.path)
  if (!find(key)) entries.set(key, entry)
}

export function keepFirst(entry: FileTabEntry, chunk: ChunkResult | null): void {
  entry.first = chunk === null ? null : markRaw(chunk)
}

export function keepText(entry: FileTabEntry, doc: TextDoc | null): void {
  entry.text = doc === null ? null : markRaw(doc)
  entry.textRev++
}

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
