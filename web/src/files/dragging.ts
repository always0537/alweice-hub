// While dragging, a browser gives only the types of what is dragged, not what it is.
import { shallowRef } from 'vue'
import type { MachineId } from '../api'

export interface Dragged {
  machine: MachineId
  paths: string[]
  dirs?: string[]
}

export const ROWS_TYPE = 'application/x-alweice-paths'

export const carriesRows = (e: DragEvent): boolean =>
  e.dataTransfer?.types.includes(ROWS_TYPE) ?? false

const areStrings = (list: unknown): list is string[] =>
  Array.isArray(list) && list.every((s) => typeof s === 'string')

export function droppedRows(e: DragEvent): Dragged | null {
  let data: unknown
  try {
    data = JSON.parse(e.dataTransfer?.getData(ROWS_TYPE) ?? '')
  } catch {
    return null
  }
  const { machine, paths, dirs = [] } = (data ?? {}) as Record<string, unknown>
  if (typeof machine !== 'string' || !areStrings(paths) || !areStrings(dirs)) return null
  return { machine, paths, dirs }
}

let source: Dragged | null = null

export const dragSource = (): Dragged | null => source

export function startDragging(rows: Dragged): void {
  source = rows
}

export function endDragging(): void {
  source = null
  dropHint.value = null
}

export const dropHint = shallowRef<{ effect: 'move' | 'copy'; x: number; y: number } | null>(null)

window.addEventListener('dragend', endDragging)
// A row removed while dragged gets no `dragend`. No pointer moves during a drag.
window.addEventListener('pointermove', endDragging)
