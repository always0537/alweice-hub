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

export function isCut(m: MachineId, path: string): boolean {
  return cutKeys.value.has(pathKey(m, path))
}

watch(panelReady, (ready) => {
  if (!ready) clipboard.value = null
})

window.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape' || e.defaultPrevented || clipboard.value === null) return
  const target = e.target as HTMLElement | null
  if (target?.dataset?.test === 'tree-item') clipboard.value = null
})
