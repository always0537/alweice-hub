// Which working folders are collapsed in the sidebar, kept in localStorage as a list of paths.
// Paths with no conversation left on Hub's list are dropped, so a folder that comes back later
// starts open.
import { ref, type Ref } from 'vue'

const STORAGE_KEY = 'alweice-hub-folders'

/** The saved paths; none when nothing (or something broken) is saved. */
function readSaved(): string[] {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '[]')
    return Array.isArray(saved) ? saved.filter((p): p is string => typeof p === 'string') : []
  } catch {
    return []
  }
}

function save(paths: string[]) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(paths))
  } catch {
    // Storage unavailable (private mode, quota): kept until the page closes.
  }
}

export function useCollapsedFolders(): {
  collapsed: Ref<string[]>
  isCollapsed: (cwd: string) => boolean
  toggle: (cwd: string) => void
  expand: (cwd: string) => void
  keepOnly: (present: Set<string>) => void
} {
  const collapsed = ref<string[]>(readSaved())

  function set(paths: string[]) {
    collapsed.value = paths
    save(paths)
  }

  return {
    collapsed,
    isCollapsed: (cwd) => collapsed.value.includes(cwd),
    toggle: (cwd) =>
      set(
        collapsed.value.includes(cwd)
          ? collapsed.value.filter((p) => p !== cwd)
          : [...collapsed.value, cwd],
      ),
    expand: (cwd) => {
      if (collapsed.value.includes(cwd)) set(collapsed.value.filter((p) => p !== cwd))
    },
    keepOnly: (present) => {
      const kept = collapsed.value.filter((p) => present.has(p))
      if (kept.length !== collapsed.value.length) set(kept)
    },
  }
}
