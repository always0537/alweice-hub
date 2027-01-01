// `alweice-hub-folders`, the old list of collapsed folders, is deleted once read.
import { ref, type Ref } from 'vue'
import { startsCollapsed, type GroupBy, type Prefs, type SortBy } from './model'

const STORAGE_KEY = 'alweice-hub-sidebar-view'
const OLD_KEY = 'alweice-hub-folders'

const GROUP_BYS: readonly GroupBy[] = ['project', 'status']
const SORT_BYS: readonly SortBy[] = ['added', 'lastSent']

function defaults(): Prefs {
  return { groupBy: 'project', sortBy: 'added', collapsed: [], expanded: [] }
}

const textsIn = (saved: unknown): string[] =>
  Array.isArray(saved) ? saved.filter((k): k is string => typeof k === 'string') : []

function readSaved(): Prefs {
  try {
    if (localStorage.getItem(OLD_KEY) !== null) localStorage.removeItem(OLD_KEY)
  } catch {
    // Storage unavailable (private mode, blocked).
  }
  let saved: unknown
  try {
    saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? 'null')
  } catch {
    saved = null
  }
  const fields: Record<string, unknown> =
    typeof saved === 'object' && saved !== null && !Array.isArray(saved)
      ? (saved as Record<string, unknown>)
      : {}
  const prefs = defaults()
  if (GROUP_BYS.includes(fields.groupBy as GroupBy)) prefs.groupBy = fields.groupBy as GroupBy
  if (SORT_BYS.includes(fields.sortBy as SortBy)) prefs.sortBy = fields.sortBy as SortBy
  prefs.collapsed = textsIn(fields.collapsed)
  prefs.expanded = textsIn(fields.expanded)
  return prefs
}

function save({ groupBy, sortBy, collapsed, expanded }: Prefs) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify({ groupBy, sortBy, collapsed, expanded }))
  } catch {
    // Storage unavailable (private mode, quota).
  }
}

export function usePrefs(): {
  prefs: Readonly<Ref<Prefs>>
  setGroupBy(g: GroupBy): void
  setSortBy(s: SortBy): void
  toggle(key: string): void
  expand(keys: string[]): void
  keepOnly(present: Set<string>): void
} {
  const prefs = ref<Prefs>(readSaved())

  function set(next: Prefs) {
    prefs.value = next
    save(next)
  }
  function setKeys(collapsed: string[], expanded: string[]) {
    const now = prefs.value
    const isSame =
      collapsed.length === now.collapsed.length && expanded.length === now.expanded.length
    if (!isSame) set({ ...now, collapsed, expanded })
  }
  const toggled = (keys: string[], key: string) =>
    keys.includes(key) ? keys.filter((k) => k !== key) : [...keys, key]

  return {
    prefs,
    setGroupBy: (groupBy) => {
      if (groupBy !== prefs.value.groupBy) set({ ...prefs.value, groupBy })
    },
    setSortBy: (sortBy) => {
      if (sortBy !== prefs.value.sortBy) set({ ...prefs.value, sortBy })
    },
    toggle: (key) => {
      const { collapsed, expanded } = prefs.value
      if (startsCollapsed(key)) setKeys(collapsed, toggled(expanded, key))
      else setKeys(toggled(collapsed, key), expanded)
    },
    expand: (keys) => {
      const { collapsed, expanded } = prefs.value
      const opened = keys.filter((k) => startsCollapsed(k) && !expanded.includes(k))
      setKeys(
        collapsed.filter((k) => !keys.includes(k)),
        [...expanded, ...opened],
      )
    },
    keepOnly: (present) => {
      const { collapsed, expanded } = prefs.value
      const kept = (keys: string[]) => keys.filter((k) => present.has(k))
      setKeys(kept(collapsed), kept(expanded))
    },
  }
}
