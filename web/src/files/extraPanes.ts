// The file lists added beside the main one (PRD-43 I7): each stays where the user puts it, and has
// a width of its own, kept with its place for this window (savedPanes.ts). A narrow screen shows
// one list at a time (`activePane`). What is the same for every list is in panes.ts.
import { computed, nextTick, reactive, ref, watch } from 'vue'
import type { MachineId } from '../api'
import { detached } from '../windows/me'
import { isOpen, post } from '../windows/messages'
import { bringToFront } from '../windows/open'
import {
  clampWidth,
  filesRoom,
  narrowScreen,
  openRightPanel,
  RIGHT_PANEL_WIDTH,
  rightPanel,
} from '../workspace/layout'
import { forgetLoaded } from './keptScroll'
import { machineGone } from './panel'
import { allPanes, MAIN, type PaneId, panes } from './panes'
import { pathKey } from './path'
import type { SavedPane } from './savedPanes'
import { closeTransfers } from './transfersView'
import { closeTrash } from './trashView'

/** The widths of the lists added; the main one's is the files panel's own (`rightPanel`). */
const widths = reactive(new Map<PaneId, number>())
/** Counts on for as long as the page lives: an id is not used again. */
let lastId = 0

export const severalPanes = computed(() => panes.extra.length > 0)

/**
 * The list a narrow screen shows, always one there is; a wide screen shows them all and leaves
 * this alone. Not `MAIN`: this module can be run before panes.ts, which imports it in a circle.
 */
export const activePane = ref<PaneId>('main')

export const paneShown = (id: PaneId): boolean => !narrowScreen.value || activePane.value === id

/** The list that stands for all of them: the one shown on a narrow screen, else the main one. */
export const frontPane = (): PaneId => (narrowScreen.value ? activePane.value : MAIN)

/** The user picked list `id` on a narrow screen: it shows, also from behind the transfers. */
export function showTab(id: PaneId): void {
  closeTransfers()
  activePane.value = id
}

export function paneWidth(id: PaneId): number {
  return id === MAIN ? rightPanel.width : (widths.get(id) ?? RIGHT_PANEL_WIDTH.initial)
}

export function setPaneWidth(id: PaneId, width: number): void {
  if (id === MAIN) rightPanel.width = clampWidth(width)
  else widths.set(id, clampWidth(width))
}

export const paneWidths = computed(() => allPanes().map((p) => paneWidth(p.id)))

/**
 * How wide the main list can be with every list in view. Wider, it only makes the lists scroll and
 * the panel stays as it is.
 */
export const mainFits = computed(
  () => filesRoom.value - paneWidths.value.reduce((sum, w) => sum + w, 0) + paneWidth(MAIN),
)

export const paneElement = (id: PaneId): HTMLElement | null =>
  document.querySelector(`[data-test=file-pane][data-pane="${id}"]`)

/** Focuses what `find` gives once it is drawn; the lists are not scrolled sideways. */
export async function focusDrawn(find: () => HTMLElement | null): Promise<void> {
  await nextTick()
  find()?.focus({ preventScroll: true })
}

/** Scrolls `strip` sideways, just enough for the whole of `item` in it to be in view. */
export function scrollToShow(item: HTMLElement, strip: HTMLElement): void {
  const at = item.getBoundingClientRect()
  const view = strip.getBoundingClientRect()
  if (at.left < view.left || at.width > view.width) strip.scrollLeft += at.left - view.left
  else if (at.right > view.right) strip.scrollLeft += at.right - view.right
}

/** Brings list `id` in view: its tab on a narrow screen, else scrolled to sideways. */
async function showPane(id: PaneId): Promise<void> {
  if (narrowScreen.value) {
    activePane.value = id
    return
  }
  await nextTick()
  const column = paneElement(id)
  if (column?.parentElement) scrollToShow(column, column.parentElement)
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

const FLASH_MS = 1000
/** The list lit for a moment, to be found among the others. */
export const flashedPane = ref<PaneId | null>(null)
let flashEnds: ReturnType<typeof setTimeout> | undefined

function flash(id: PaneId): void {
  flashedPane.value = id
  clearTimeout(flashEnds)
  flashEnds = setTimeout(() => (flashedPane.value = null), FLASH_MS)
}

/**
 * Shows folder `path` of machine `m`, from a link, in a list of its own: the one added that has it
 * as its root, else a new one. The main list stays where it is, and so does the focus. A detached
 * window has no lists: the main one comes to the front and shows it. To be called in a click there.
 */
export function openFolderLink(m: MachineId, path: string): void {
  if (detached.value) {
    void openInMain(m, path)
    return
  }
  const key = pathKey(m, path)
  const there = panes.extra.find(
    ({ location: loc }) => loc?.machine === m && pathKey(m, loc.root) === key,
  )
  if (!there) {
    addPane({ machine: m, path })
    return
  }
  closeTransfers()
  closeTrash(there.id)
  openRightPanel()
  void showPane(there.id)
  flash(there.id)
}

async function openInMain(machine: MachineId, path: string): Promise<void> {
  // Not found by its name, it may still be there: then only it does not come to the front.
  if (!(await bringToFront('main')) && !(await isOpen('main'))) return
  post('folder', { machine, path })
}

/** Puts back the lists kept, in place of any there, the one at `active` current. */
export function restorePanes(saved: SavedPane[], active = 0): void {
  widths.clear()
  panes.extra = saved.map(({ width, ...location }) => {
    const id = `p${++lastId}`
    widths.set(id, width)
    return { id, location, scrollTop: 0, moves: 0 }
  })
  activePane.value = allPanes()[active]?.id ?? MAIN
}

/** Where the current list is among them all, as it is kept. */
export const activeToKeep = (): number =>
  Math.max(0, allPanes().findIndex((p) => p.id === activePane.value))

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

/** Closes list `id`; the one right of it is current in its place, else the one left. */
export function closePane(id: PaneId): void {
  const list = allPanes()
  const at = list.findIndex((p) => p.id === id)
  const pane = list[at]
  if (!pane || id === MAIN) return
  if (activePane.value === id) activePane.value = (list[at + 1] ?? list[at - 1]!).id
  // An answer still on its way to it (a path typed) is out of date.
  pane.moves++
  forgetLoaded(pane)
  panes.extra = panes.extra.filter((p) => p.id !== id)
  widths.delete(id)
}
