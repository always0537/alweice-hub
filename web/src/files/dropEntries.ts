import type { UploadEntry } from './uploads'

export type Dropped = { entry: FileSystemEntry } | { file: File }

/** To be called while the drop event is handled: the items of `dt` are empty after it. */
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

/** `readEntries` gives a part at a time, until an empty one. */
async function childrenOf(d: FileSystemDirectoryEntry): Promise<FileSystemEntry[]> {
  const reader = d.createReader()
  const all: FileSystemEntry[] = []
  for (;;) {
    const part = await new Promise<FileSystemEntry[]>((ok, fail) => reader.readEntries(ok, fail))
    if (part.length === 0) return all
    all.push(...part)
  }
}

async function walk(e: FileSystemEntry, rel: string, out: UploadEntry[]): Promise<void> {
  if (e.isFile) {
    try {
      const file = await fileOf(e as FileSystemFileEntry)
      out.push({ rel, kind: 'file', size: file.size, file })
    } catch {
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

export async function entriesOf(dropped: Dropped[]): Promise<UploadEntry[]> {
  const out: UploadEntry[] = []
  for (const d of dropped) {
    if ('file' in d) out.push({ rel: d.file.name, kind: 'file', size: d.file.size, file: d.file })
    else await walk(d.entry, d.entry.name, out)
  }
  return out
}
