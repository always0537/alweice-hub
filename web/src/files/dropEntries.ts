// What was dropped from the desktop on the tree, as items to upload (PRD-38 C7): files, and
// folders with everything in them, empty folders too (a folder chosen with the file input
// cannot list those).
import type { UploadEntry } from './uploads'

/** One thing dropped: an entry to walk, or, in a browser without entries, just a file. */
export type Dropped = { entry: FileSystemEntry } | { file: File }

/**
 * What `dt` holds. Called while the drop event is handled: its items are empty once it is over,
 * so they are taken now and walked later.
 */
export function droppedOf(dt: DataTransfer): Dropped[] {
  const items = [...dt.items].filter((i) => i.kind === 'file')
  if (items.length === 0 || typeof items[0]!.webkitGetAsEntry !== 'function') {
    return [...dt.files].map((file) => ({ file }))
  }
  return items.flatMap((i): Dropped[] => {
    const entry = i.webkitGetAsEntry()
    if (entry) return [{ entry }]
    const file = i.getAsFile()
    return file ? [{ file }] : []
  })
}

const fileOf = (e: FileSystemFileEntry) => new Promise<File>((ok, fail) => e.file(ok, fail))

/** Everything in folder `d`: its reader gives a part at a time, until an empty one. */
async function childrenOf(d: FileSystemDirectoryEntry): Promise<FileSystemEntry[]> {
  const reader = d.createReader()
  const all: FileSystemEntry[] = []
  for (;;) {
    const part = await new Promise<FileSystemEntry[]>((ok, fail) => reader.readEntries(ok, fail))
    if (part.length === 0) return all
    all.push(...part)
  }
}

// An item the browser cannot read (gone, or not allowed since the drop) is left out: it gives
// no reason to show, and the rest still goes.
async function walk(e: FileSystemEntry, rel: string, out: UploadEntry[]): Promise<void> {
  if (e.isFile) {
    try {
      const file = await fileOf(e as FileSystemFileEntry)
      out.push({ rel, kind: 'file', size: file.size, file })
    } catch {
      // Left out, as said above.
    }
    return
  }
  if (!e.isDirectory) return
  let children: FileSystemEntry[]
  try {
    children = await childrenOf(e as FileSystemDirectoryEntry)
  } catch {
    return
  }
  if (children.length === 0) out.push({ rel, kind: 'dir', size: 0, file: null })
  for (const child of children) await walk(child, `${rel}/${child.name}`, out)
}

/** The items to upload of `dropped`, by their paths from where they were dropped. */
export async function entriesOf(dropped: Dropped[]): Promise<UploadEntry[]> {
  const out: UploadEntry[] = []
  for (const d of dropped) {
    if ('file' in d) out.push({ rel: d.file.name, kind: 'file', size: d.file.size, file: d.file })
    else await walk(d.entry, d.entry.name, out)
  }
  return out
}
