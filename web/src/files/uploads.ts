// Uploading from this device into a folder of any machine (PRD-38 C7).
import type { MachineId } from '../api'
import { planUpload } from './manage'

/** One item to upload, by its path under the folder it goes in (`/` between names). */
export interface UploadEntry {
  rel: string
  kind: 'file' | 'dir'
  size: number
  /** `null` for an empty folder. */
  file: File | null
}

/** Uploads `entries` into folder `dest` of machine `m`. */
export function startUpload(m: MachineId, dest: string, entries: UploadEntry[]): void {
  void planUpload(
    m,
    dest,
    entries.map(({ rel, kind, size }) => ({ rel, kind, size })),
  )
}
