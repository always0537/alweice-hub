import { computed, nextTick, reactive, ref, watch } from 'vue'
import type { MachineId } from '../api'
import { detached } from '../windows/me'
import { isOpen, post } from '../windows/messages'
import { bringToFront } from '../windows/open'
import {
  clampWidth,
  filesRoom,
  narrowScreen,
  RIGHT_PANEL_WIDTH,
  rightPanel,
} from '../workspace/layout'
import { showRight } from '../workspace/rightView'
import { forgetLoaded } from './keptScroll'
import { machineGone } from './panel'
import { allPanes, MAIN, type PaneId, panes } from './panes'
import { pathKey } from './path'
import type { SavedPane } from './savedPanes'
import { closeTransfers } from './transfersView'
import { closeTrash } from './trashView'

const widths = reactive(new Map<PaneId, number>())
let lastId = 0

export const severalPanes = computed(() => panes.extra.length > 0)

/** Not `MAIN`: this module can run before panes.ts, which imports it in a circle. */
export const activePane = ref<PaneId>('main')

export const paneShown = (id: PaneId): boolean => !narrowScreen.value || activePane.value === id

export const frontPane = (): PaneId => (narrowScreen.value ? activePane.value : MAIN)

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

export const mainFits = computed(
  () => filesRoom.value - paneWidths.value.reduce((sum, w) => sum + w, 0) + paneWidth(MAIN),
)

export const paneElement = (id: PaneId): HTMLElement | null =>
  document.querySelector(`[data-test=file-pane][data-pane="${id}"]`)

export async function focusDrawn(find: () => HTMLElement | null): Promise<void> {
  await nextTick()
  find()?.focus({ preventScroll: true })
}

export function scrollToShow(item: HTMLElement, strip: HTMLElement): void {
  const at = item.getBoundingClientRect()
  const view = strip.getBoundingClientRect()
  if (at.left < view.left || at.width > view.width) strip.scrollLeft += at.left - view.left
  else if (at.right > view.right) strip.scrollLeft += at.right - view.right
}

async function showPane(id: PaneId): Promise<void> {
  if (narrowScreen.value) {
    activePane.value = id
    return
  }
  await nextTick()
  const column = paneElement(id)
  if (column?.parentElement) scrollToShow(column, column.parentElement)
}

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
  showRight('files')
  void showPane(id)
  return id
}

const FLASH_MS = 1000
export const flashedPane = ref<PaneId | null>(null)
let flashEnds: ReturnType<typeof setTimeout> | undefined

function flash(id: PaneId): void {
  flashedPane.value = id
  clearTimeout(flashEnds)
  flashEnds = setTimeout(() => (flashedPane.value = null), FLASH_MS)
}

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
  showRight('files')
  void showPane(there.id)
  flash(there.id)
}

async function openInMain(machine: MachineId, path: string): Promise<void> {
  if (!(await bringToFront('main')) && !(await isOpen('main'))) return
  post('folder', { machine, path })
}

export function restorePanes(saved: SavedPane[], active = 0): void {
  widths.clear()
  panes.extra = saved.map(({ width, ...location }) => {
    const id = `p${++lastId}`
    widths.set(id, width)
    return { id, location, scrollTop: 0, moves: 0 }
  })
  activePane.value = allPanes()[active]?.id ?? MAIN
}

export const activeToKeep = (): number =>
  Math.max(0, allPanes().findIndex((p) => p.id === activePane.value))

export const panesToKeep = (): SavedPane[] =>
  panes.extra.flatMap(({ id, location }) => (location ? [{ ...location, width: paneWidth(id) }] : []))

export function closePanesGone(): void {
  watch(
    () => panes.extra.filter((p) => p.location && machineGone(p.location.machine)).map((p) => p.id),
    (gone) => gone.forEach(closePane),
    { immediate: true },
  )
}

export function closePane(id: PaneId): void {
  const list = allPanes()
  const at = list.findIndex((p) => p.id === id)
  const pane = list[at]
  if (!pane || id === MAIN) return
  if (activePane.value === id) activePane.value = (list[at + 1] ?? list[at - 1]!).id
  pane.moves++
  forgetLoaded(pane)
  panes.extra = panes.extra.filter((p) => p.id !== id)
  widths.delete(id)
}
