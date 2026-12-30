import { ref, type Ref } from 'vue'
import type { MachineId } from '../../api'

const STORAGE_KEY = 'alweice-hub-sidebar-machines'

function readSaved(): MachineId[] {
  let saved: unknown
  try {
    saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? 'null')
  } catch {
    saved = null
  }
  return Array.isArray(saved) ? saved.filter((m): m is string => typeof m === 'string') : []
}

function save(collapsed: MachineId[]) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(collapsed))
  } catch {
    // Storage unavailable (private mode, quota).
  }
}

export function useMachinePrefs(): {
  collapsed: Readonly<Ref<MachineId[]>>
  toggle(m: MachineId): void
  expand(m: MachineId): void
  keepOnly(present: Set<MachineId>): void
} {
  const collapsed = ref<MachineId[]>(readSaved())

  function set(next: MachineId[]) {
    collapsed.value = next
    save(next)
  }

  return {
    collapsed,
    toggle: (m) => {
      const now = collapsed.value
      set(now.includes(m) ? now.filter((x) => x !== m) : [...now, m])
    },
    expand: (m) => {
      if (collapsed.value.includes(m)) set(collapsed.value.filter((x) => x !== m))
    },
    keepOnly: (present) => {
      const kept = collapsed.value.filter((m) => present.has(m))
      if (kept.length !== collapsed.value.length) set(kept)
    },
  }
}
