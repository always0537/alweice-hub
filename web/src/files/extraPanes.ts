// The file lists added beside the main one (PRD-43 I7): each stays where the user puts it, and has
// a width of its own, kept with its place for this window (savedPanes.ts). What is the same for
// every list is in panes.ts.
import { computed, nextTick, reactive, watch } from 'vue'
import type { MachineId } from '../api'
import { clampWidth, openRightPanel, RIGHT_PANEL_WIDTH, rightPanel } from '../workspace/layout'
import { forgetLoaded } from './keptScroll'
import { machineGone } from './panel'
import { allPanes, MAIN, type PaneId, panes } from './panes'
import type { SavedPane } from './savedPanes'
import { closeTransfers } from './transfersView'

/** The widths of the lists added; the main one's is the files panel's own (`rightPanel`). */
const widths = reactive(new Map<PaneId, number>())
/** Counts on for as long as the page lives: an id is not used again. */
let lastId = 0

/** Whether there are lists beside the main one. */
export const severalPanes = computed(() => panes.extra.length > 0)

export function paneWidth(id: PaneId): number {
  return id === MAIN ? rightPanel.width : (widths.get(id) ?? RIGHT_PANEL_WIDTH.initial)
}

export function setPaneWidth(id: PaneId, width: number): void {
  if (id === MAIN) rightPanel.width = clampWidth(width)
  else widths.set(id, clampWidth(width))
}

/** Every list's width, in the order of the lists. */
export const paneWidths = computed(() => allPanes().map((p) => paneWidth(p.id)))

export const paneElement = (id: PaneId): HTMLElement | null =>
  document.querySelector(`[data-test=file-pane][data-pane="${id}"]`)

/** Scrolls the lists sideways, just enough for the whole of list `id` to be in view. */
async function showPane(id: PaneId): Promise<void> {
  await nextTick()
  const column = paneElement(id)
  const columns = column?.parentElement
  if (!column || !columns) return
  const at = column.getBoundingClientRect()
  const view = columns.getBoundingClientRect()
  if (at.left < view.left || at.width > view.width) columns.scrollLeft += at.left - view.left
  else if (at.right > view.right) columns.scrollLeft += at.right - view.right
}

/**
 * Adds a list after the others, at `at` or where the main one is, and shows it. The focus stays:
 * whoever asked for the list knows where it belongs.
 */
export function addPane(at?: { machine: MachineId; path: string }): PaneId {
  const main = panes.main.location
  const machine = at?.machine ?? main?.machine ?? 'local'
  const root = at?.path ?? main?.root ?? '~'
  const id = `p${++lastId}`
  panes.extra = [
    ...panes.extra,
    { id, location: { machine, root, expanded: [] }, scrollTop: 0, moves: 0 },
  ]
  closeTransfers()
  // After the list is there: opened with the main one alone, the panel could close the sidebar.
  openRightPanel()
  void showPane(id)
  return id
}

/** Puts back the lists kept, in place of any there. */
export function restorePanes(saved: SavedPane[]): void {
  widths.clear()
  panes.extra = saved.map(({ width, ...location }) => {
    const id = `p${++lastId}`
    widths.set(id, width)
    return { id, location, scrollTop: 0, moves: 0 }
  })
}

/** The lists added, as they are kept. */
export const panesToKeep = (): SavedPane[] =>
  panes.extra.flatMap(({ id, location }) => (location ? [{ ...location, width: paneWidth(id) }] : []))

/** Closes the lists on a machine once it is removed; the focus stays where it is. */
export function closePanesGone(): void {
  watch(
    () => panes.extra.filter((p) => p.location && machineGone(p.location.machine)).map((p) => p.id),
    (gone) => gone.forEach(closePane),
    { immediate: true },
  )
}

export function closePane(id: PaneId): void {
  const pane = panes.extra.find((p) => p.id === id)
  if (!pane) return
  // An answer still on its way to it (a path typed) is out of date.
  pane.moves++
  forgetLoaded(pane)
  panes.extra = panes.extra.filter((p) => p.id !== id)
  widths.delete(id)
}
