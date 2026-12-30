import type { MachineId } from '../api'
import { startUpload } from './uploads'

const inputs = {
  files: null as HTMLInputElement | null,
  folder: null as HTMLInputElement | null,
}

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

export function pickFiles(m: MachineId, dest: string): void {
  open(inputs.files, m, dest)
}

export function pickFolder(m: MachineId, dest: string): void {
  open(inputs.folder, m, dest)
}

export function picked(input: HTMLInputElement): void {
  const files = [...(input.files ?? [])]
  // Emptied: choosing the same files again fires no `change` otherwise.
  input.value = ''
  const t = target
  target = null
  if (t === null || files.length === 0) return
  startUpload(
    t.machine,
    t.dest,
    // `webkitRelativePath` starts with the chosen folder's own name.
    files.map((file) => ({
      rel: file.webkitRelativePath || file.name,
      kind: 'file' as const,
      size: file.size,
      file,
    })),
  )
}
