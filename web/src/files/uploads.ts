// Uploading from this device into a folder of any machine (PRD-38 C7). The core is asked first
// where each item goes and which take a name already there; those are all asked about before
// anything is sent (decision 16), then the items go one at a time. One batch is uploaded at a
// time, to the machine and folder it was started for whatever the panel shows meanwhile; others
// chosen meanwhile wait their turn.
import { reactive } from 'vue'
import { ApiError, type MachineId, Unreachable } from '../api'
import { texts } from '../texts'
import { askConflicts } from './conflicts'
import {
  type Answers,
  type Conflict,
  type ItemError,
  planUpload,
  UploadAborted,
  uploadFile,
} from './manage'
import { notify, type NoticeItem } from './notice'
import { baseName, joinPath, movedPath, parentOf, pathKey } from './path'
import { refreshFolder, treeState } from './tree'

/** One item to upload, by its path under the folder it goes in (`/` between names). */
export interface UploadEntry {
  rel: string
  kind: 'file' | 'dir'
  size: number
  /** `null` for an empty folder. */
  file: File | null
}

/** One item to be sent: where to, and what to do should that name be taken. */
interface Send {
  entry: UploadEntry
  /** Its path under the folder, as the core will name it. */
  target: string
  renamed: boolean
  path: string
  conflict: 'replace' | 'keep' | 'fail'
}

const lastName = (rel: string) => rel.split('/').filter((n) => n !== '').at(-1) ?? rel

function errorOf(e: unknown): ItemError | null {
  if (e instanceof ApiError) return { code: e.code, message: e.message }
  if (e instanceof Unreachable) return { code: 'UNREACHABLE', message: texts.cantReachShort }
  return null
}

/** The conflict `target` is in: at it, or at a folder above it. */
function conflictAt(conflicts: Map<string, Conflict>, target: string): Conflict | null {
  const names = target.split('/')
  for (let i = 1; i <= names.length; i++) {
    const c = conflicts.get(names.slice(0, i).join('/'))
    if (c) return c
  }
  return null
}

/**
 * What of `entries` is to be sent into `dest` on machine `m`, as the core planned and the user
 * answered; `null` when the question was closed (nothing is sent then).
 */
async function planned(m: MachineId, dest: string, entries: UploadEntry[]): Promise<Send[] | null> {
  const plan = await planUpload(
    m,
    dest,
    entries.map(({ rel, kind, size }) => ({ rel, kind, size })),
  )
  let answers: Answers = {}
  if (plan.conflicts.length > 0) {
    const asked = await askConflicts(
      plan.conflicts.map((c) => ({
        key: c.rel,
        name: lastName(c.rel),
        existing: c.existing,
        incoming: c.incoming,
      })),
    )
    if (asked === null) return null
    answers = asked
  }
  const conflicts = new Map(plan.conflicts.map((c) => [c.rel, c]))
  // A conflict's answer goes with the first item sent at or under it: the core deals with the
  // name then, and the items after it find the way clear (I15).
  const answered = new Set<string>()
  const sends: Send[] = []
  entries.forEach((entry, i) => {
    const item = plan.items[i]
    const target = item?.target ?? entry.rel
    let conflict: Send['conflict'] = 'fail'
    const c = conflictAt(conflicts, target)
    if (c) {
      const answer = answers[c.rel] ?? 'skip'
      if (answer === 'skip') return
      if (!answered.has(c.rel)) {
        answered.add(c.rel)
        conflict = answer
      }
    }
    sends.push({
      entry,
      target,
      renamed: item?.renamed ?? false,
      path: joinPath(m, dest, target),
      conflict,
    })
  })
  return sends
}

/** How a file sent to `path` went, for the result: its name, and the one it took if another. */
function sentAs(m: MachineId, s: Send, path: string): NoticeItem {
  const name = lastName(s.entry.rel)
  const saved = baseName(m, path)
  if (saved !== name) return { name, savedAs: saved }
  // Only a folder above took another name: the whole path says which.
  if (s.renamed) return { name: s.entry.rel, savedAs: s.target }
  return { name }
}

/** The file being sent, for the bar at the bottom of the panel; `null` while none is. */
export interface UploadProgress {
  /** Which file of the batch, from 1. */
  index: number
  /** How many files the batch sends: not those skipped, nor empty folders. */
  count: number
  name: string
  /** Bytes sent of the batch, and of all its files. */
  done: number
  total: number
}

export const uploadState = reactive({ progress: null as UploadProgress | null })

interface Batch {
  machine: MachineId
  dest: string
  entries: UploadEntry[]
}

/** The batch under way: whether it was called off, and how to stop the file being sent. */
interface Running {
  cancelled: boolean
  abort: (() => void) | null
}

const waiting: Batch[] = []
let running: Running | null = null

/** Sends `s`; once more when a remote machine had to sign in again first (ADR-38-3). */
async function send(m: MachineId, s: Send, run: Running, onProgress: (loaded: number) => void) {
  for (let again = true; ; again = false) {
    const upload = uploadFile(m, s.path, s.entry.file, s.conflict, onProgress)
    run.abort = upload.abort
    try {
      return await upload.done
    } catch (e) {
      if (!(again && !run.cancelled && e instanceof ApiError && e.code === 'MACHINE_UNREACHABLE')) {
        throw e
      }
    } finally {
      run.abort = null
    }
  }
}

/** Reads again the folders of machine `m` the upload put items in, as far as the tree shows them. */
function readAgain(m: MachineId, folders: string[]) {
  const seen = new Set<string>()
  for (const folder of folders) {
    const key = pathKey(m, folder)
    if (seen.has(key)) continue
    seen.add(key)
    if (treeState.machine === m && treeState.folders.has(key)) void refreshFolder(m, folder)
  }
}

/**
 * Uploads `b`, and shows how it went; whether the batches waiting may go on (not once it was
 * called off, nor once the connection failed: the next ones would most likely fail too).
 */
async function uploadBatch(b: Batch, run: Running): Promise<boolean> {
  const m = b.machine
  let sends: Send[] | null
  try {
    sends = await planned(m, b.dest, b.entries)
  } catch (e) {
    const error = errorOf(e)
    if (error === null) throw e
    notify({ action: 'Uploaded', items: b.entries.map((x) => ({ name: lastName(x.rel), error })) })
    return true
  }
  if (sends === null || sends.length === 0) return true

  const files = sends.filter((s) => s.entry.kind === 'file')
  const progress: UploadProgress = {
    index: 0,
    count: files.length,
    name: '',
    done: 0,
    total: files.reduce((n, s) => n + s.entry.size, 0),
  }
  const items: NoticeItem[] = []
  const folders = [b.dest]
  let total = files.length
  let goOn = true
  let sent = 0
  for (const [i, s] of sends.entries()) {
    if (run.cancelled) {
      goOn = false
      break
    }
    const isFile = s.entry.kind === 'file'
    if (isFile) {
      progress.index += 1
      progress.name = lastName(s.entry.rel)
      uploadState.progress = { ...progress }
    }
    const before = progress.done
    try {
      sent += 1
      const done = await send(m, s, run, (loaded) => {
        if (isFile && uploadState.progress) uploadState.progress.done = before + loaded
      })
      const moved = done.dirRenamed
      if (moved) {
        for (const later of sends.slice(i + 1)) {
          later.path = movedPath(m, later.path, moved.from, moved.to) ?? later.path
        }
        folders.push(parentOf(m, moved.to) ?? b.dest)
      }
      if (isFile) items.push(sentAs(m, s, done.path))
    } catch (e) {
      if (e instanceof UploadAborted) {
        goOn = false
        break
      }
      const error = errorOf(e)
      if (error === null) throw e
      items.push({ name: lastName(s.entry.rel), error })
      // An empty folder counts only when it could not be made.
      if (!isFile) total += 1
      if (error.code === 'UPLOAD_STOPPED') {
        goOn = false
        break
      }
    } finally {
      if (isFile) progress.done = before + s.entry.size
    }
  }
  uploadState.progress = null
  if (items.length > 0 || !goOn) notify({ action: 'Uploaded', items, total })
  if (sent > 0) readAgain(m, folders)
  return goOn
}

async function runWaiting(): Promise<void> {
  const run: Running = { cancelled: false, abort: null }
  running = run
  try {
    for (let b = waiting.shift(); b && running === run; b = waiting.shift()) {
      run.cancelled = false
      if (!(await uploadBatch(b, run))) waiting.length = 0
    }
  } catch (e) {
    waiting.length = 0
    console.error(e)
  } finally {
    if (running === run) {
      running = null
      uploadState.progress = null
    }
  }
}

/** Uploads `entries` into folder `dest` of machine `m`, after the batches before it. */
export function startUpload(m: MachineId, dest: string, entries: UploadEntry[]): void {
  waiting.push({ machine: m, dest, entries })
  if (running === null) void runWaiting()
}

/** Stops the file being sent (the core keeps nothing of it) and the batches waiting. */
export function cancelUpload(): void {
  waiting.length = 0
  if (running === null) return
  running.cancelled = true
  running.abort?.()
}

/** Drops every batch, under way or waiting; for tests. */
export function resetUploads(): void {
  cancelUpload()
  running = null
  uploadState.progress = null
}
