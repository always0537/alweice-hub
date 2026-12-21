// Choosing files or a folder of this device to upload (PRD-38 C7), with the hidden inputs of
// `UploadInputs.vue`: opened for a folder of a machine, what is chosen is uploaded there.
import type { MachineId } from '../api'
import { startUpload } from './uploads'

const inputs = {
  files: null as HTMLInputElement | null,
  folder: null as HTMLInputElement | null,
}

/** Where what is chosen next goes. */
let target: { machine: MachineId; dest: string } | null = null

export function setUploadInputs(files: HTMLInputElement | null, folder: HTMLInputElement | null) {
  inputs.files = files
  inputs.folder = folder
}

function open(input: HTMLInputElement | null, m: MachineId, dest: string) {
  if (!input) return
  target = { machine: m, dest }
  input.click()
}

/** Asks for files to upload into folder `dest` of machine `m`. */
export function pickFiles(m: MachineId, dest: string): void {
  open(inputs.files, m, dest)
}

/** Asks for a folder to upload, with all in it, into folder `dest` of machine `m`. */
export function pickFolder(m: MachineId, dest: string): void {
  open(inputs.folder, m, dest)
}

/** `input` was given its files: they go where it was opened for. */
export function picked(input: HTMLInputElement): void {
  const files = [...(input.files ?? [])]
  // Emptied so choosing the same files again is a change too.
  input.value = ''
  const t = target
  target = null
  if (t === null || files.length === 0) return
  startUpload(
    t.machine,
    t.dest,
    // A folder's files carry their path from the folder chosen, its own name first.
    files.map((file) => ({
      rel: file.webkitRelativePath || file.name,
      kind: 'file' as const,
      size: file.size,
      file,
    })),
  )
}
