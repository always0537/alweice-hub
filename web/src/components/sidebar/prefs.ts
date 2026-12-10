// How the sidebar is shown, kept in this browser's localStorage: grouped by project or by status,
// sorted by when added or by the last send, and which groups are collapsed (by their keys from
// `buildTree`). Each field is checked on reading; a broken one is taken as its default. Keys of
// groups that no longer exist are dropped with `keepOnly`, so a group that comes back later starts
// open. The old list of collapsed folders (`alweice-hub-folders`, keyed differently) is not moved
// over: it is deleted once read.
import { ref, type Ref } from 'vue'
import type { GroupBy, Prefs, SortBy } from './model'

const STORAGE_KEY = 'alweice-hub-sidebar-view'
const OLD_KEY = 'alweice-hub-folders'

const GROUP_BYS: readonly GroupBy[] = ['project', 'status']
const SORT_BYS: readonly SortBy[] = ['added', 'lastSent']

function defaults(): Prefs {
  return { groupBy: 'project', sortBy: 'added', collapsed: [] }
}

/** What is saved, each field checked; the default for a field missing or broken. */
function readSaved(): Prefs {
  try {
    if (localStorage.getItem(OLD_KEY) !== null) localStorage.removeItem(OLD_KEY)
  } catch {
    // Storage unavailable (private mode, blocked): there is no old key to delete either.
  }
  let saved: unknown
  try {
    saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? 'null')
  } catch {
    // Nothing readable is saved (broken JSON, storage unavailable): the defaults, below.
    saved = null
  }
  const fields: Record<string, unknown> =
    typeof saved === 'object' && saved !== null && !Array.isArray(saved)
      ? (saved as Record<string, unknown>)
      : {}
  const prefs = defaults()
  if (GROUP_BYS.includes(fields.groupBy as GroupBy)) prefs.groupBy = fields.groupBy as GroupBy
  if (SORT_BYS.includes(fields.sortBy as SortBy)) prefs.sortBy = fields.sortBy as SortBy
  if (Array.isArray(fields.collapsed)) {
    prefs.collapsed = fields.collapsed.filter((k): k is string => typeof k === 'string')
  }
  return prefs
}

function save(prefs: Prefs) {
  try {
    localStorage.setItem(
      STORAGE_KEY,
      JSON.stringify({ groupBy: prefs.groupBy, sortBy: prefs.sortBy, collapsed: prefs.collapsed }),
    )
  } catch {
    // Storage unavailable (private mode, quota): kept until the page closes.
  }
}

/**
 * The sidebar's view preferences, read from localStorage on every call: call it once (in the
 * sidebar) and pass the result down.
 */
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
  const setCollapsed = (collapsed: string[]) => set({ ...prefs.value, collapsed })

  return {
    prefs,
    setGroupBy: (groupBy) => {
      if (groupBy !== prefs.value.groupBy) set({ ...prefs.value, groupBy })
    },
    setSortBy: (sortBy) => {
      if (sortBy !== prefs.value.sortBy) set({ ...prefs.value, sortBy })
    },
    toggle: (key) => {
      const { collapsed } = prefs.value
      setCollapsed(
        collapsed.includes(key) ? collapsed.filter((k) => k !== key) : [...collapsed, key],
      )
    },
    expand: (keys) => {
      const kept = prefs.value.collapsed.filter((k) => !keys.includes(k))
      if (kept.length !== prefs.value.collapsed.length) setCollapsed(kept)
    },
    keepOnly: (present) => {
      const kept = prefs.value.collapsed.filter((k) => present.has(k))
      if (kept.length !== prefs.value.collapsed.length) setCollapsed(kept)
    },
  }
}
