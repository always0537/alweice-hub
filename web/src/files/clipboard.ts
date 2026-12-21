// What was cut or copied in the files panel's tree (PRD-38 C6b), to paste into a folder of the
// same machine, or of another one (PRD-39 S7). Only in this window's memory: reloading the page,
// signing out or locking forgets it. Rows cut show faded until they are pasted or Escape calls the
// cut off.
import { computed, shallowRef, watch } from 'vue'
import type { MachineId } from '../api'
import { panelReady } from './panel'
import { pathKey } from './path'

export interface Clip {
  machine: MachineId
  op: 'copy' | 'move'
  paths: string[]
}

export const clipboard = shallowRef<Clip | null>(null)

export function setClipboard(clip: Clip | null): void {
  clipboard.value = clip
}

const cutKeys = computed(() => {
  const clip = clipboard.value
  if (clip?.op !== 'move') return new Set<string>()
  return new Set(clip.paths.map((p) => pathKey(clip.machine, p)))
})

/** Whether `path` of machine `m` was cut and waits to be pasted: its row shows faded. */
export function isCut(m: MachineId, path: string): boolean {
  return cutKeys.value.has(pathKey(m, path))
}

watch(panelReady, (ready) => {
  if (!ready) clipboard.value = null
})

// Escape on a row of the tree calls off what was cut or copied. Only on a row itself: Escape in
// the row's menu or in a name field closes those, and never reaches a row.
window.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape' || e.defaultPrevented || clipboard.value === null) return
  const target = e.target as HTMLElement | null
  if (target?.dataset?.test === 'tree-item') clipboard.value = null
})
