// The rows being dragged from a file list of this window (PRD-43 I4). While dragging, a browser
// gives only the types of what is dragged, not what it is, so it is noted here as the drag starts.
// Rows dragged in from another window have no note. Also what the pointer says a drop would do
// (DropHint).
import { shallowRef } from 'vue'
import type { MachineId } from '../api'

export interface Dragged {
  machine: MachineId
  paths: string[]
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

/** What a drop where the pointer is would do, and where that is; `null` for nothing to say. */
export const dropHint = shallowRef<{ effect: 'move' | 'copy'; x: number; y: number } | null>(null)

window.addEventListener('dragend', endDragging)
// A row gone meanwhile (its file deleted) gets no `dragend`. No pointer moves during a drag: one
// that does says it is over.
window.addEventListener('pointermove', endDragging)
