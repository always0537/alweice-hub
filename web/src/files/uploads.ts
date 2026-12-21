// Uploading from this device into a folder of any machine (PRD-38 C7). The core is asked first
// where each item goes and which take a name already there; those are all asked about before
// anything is sent (decision 16), then the items go one at a time.
import { ApiError, type MachineId, Unreachable } from '../api'
import { texts } from '../texts'
import { askConflicts } from './conflicts'
import { type Answers, type Conflict, type ItemError, planUpload, uploadFile } from './manage'
import { notify, type NoticeItem } from './notice'
import { baseName, joinPath, movedPath } from './path'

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

/** Uploads `entries` into folder `dest` of machine `m`, and shows how it went. */
async function uploadBatch(m: MachineId, dest: string, entries: UploadEntry[]): Promise<void> {
  let sends: Send[] | null
  try {
    sends = await planned(m, dest, entries)
  } catch (e) {
    const error = errorOf(e)
    if (error === null) throw e
    notify({ action: 'Uploaded', items: entries.map((x) => ({ name: lastName(x.rel), error })) })
    return
  }
  if (sends === null || sends.length === 0) return
  const items: NoticeItem[] = []
  for (const [i, s] of sends.entries()) {
    try {
      const done = await uploadFile(m, s.path, s.entry.file, s.conflict, () => {}).done
      const moved = done.dirRenamed
      if (moved) {
        for (const later of sends.slice(i + 1)) {
          later.path = movedPath(m, later.path, moved.from, moved.to) ?? later.path
        }
      }
      if (s.entry.kind === 'file') items.push(sentAs(m, s, done.path))
    } catch (e) {
      const error = errorOf(e)
      if (error === null) throw e
      items.push({ name: lastName(s.entry.rel), error })
    }
  }
  if (items.length > 0) notify({ action: 'Uploaded', items })
}

/** Uploads `entries` into folder `dest` of machine `m`. */
export function startUpload(m: MachineId, dest: string, entries: UploadEntry[]): void {
  uploadBatch(m, dest, entries).catch((e) => console.error(e))
}
