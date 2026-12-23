// The two sides of the workspace (PRD-37), the sidebar and the files panel, with what keeps them
// and fits them to the window. Only a main window has them: a detached one is its tabs, and what
// is kept of the sides (widths, open or not, where the lists are) is not its to write.
import { computed, onScopeDispose, reactive, watch } from 'vue'
import type { Router } from 'vue-router'
import { paneWidths, severalPanes } from '../files/extraPanes'
import { startFilePanel } from '../files/panel'
import { startTransfersView } from '../files/transfersView'
import { startTrashView } from '../files/trashView'
import { useSidebarLayout } from '../useSidebarLayout'
import {
  filesRoom,
  fitLastList,
  fitLayout,
  fitLists,
  listsWidth,
  MAIN_MIN_WIDTH,
  rightPanel,
  type Side,
  windowWidth,
} from './layout'
import { minSize } from './parts'
import { layout } from './tabs'

/** The least width the main area is to keep: split, what its parts need side by side. */
export function mainMinWidth(): number {
  const { root } = layout.value
  return root.kind === 'part' ? MAIN_MIN_WIDTH : minSize(root).width
}

/** Lasts as long as the scope it is called in; `startTabs` was called before. */
export function startSides(router: Router) {
  const { width, collapsed } = useSidebarLayout()

  const sidebarSide = () => ({ open: !collapsed.value, width: width.value })
  const filesWidth = computed(() =>
    severalPanes.value
      ? listsWidth(windowWidth(), sidebarSide(), paneWidths.value, mainMinWidth())
      : rightPanel.width,
  )

  watch(
    () => listsWidth(windowWidth(), sidebarSide(), [Infinity], mainMinWidth()),
    (room) => (filesRoom.value = room),
    { immediate: true },
  )

  /** The columns on a wide screen: the sidebar and the files panel where open, the main area. */
  const columns = computed(() =>
    [
      collapsed.value ? null : `${width.value}px`,
      'minmax(0,1fr)',
      rightPanel.open ? `${filesWidth.value}px` : null,
    ]
      .filter((c) => c !== null)
      .join(' '),
  )

  /**
   * Keeps the main area wide enough (`fitLayout`): `changed` is the side just opened or widened,
   * `null` for the window resized, the page loaded or the parts needing more.
   */
  function fit(changed: 'left' | 'right' | null) {
    const w = window.innerWidth
    const mainMin = mainMinWidth()
    if (severalPanes.value) {
      const out = fitLists(w, sidebarSide(), rightPanel.open, changed, mainMin)
      collapsed.value = !out.left.open
      width.value = out.left.width
      rightPanel.open = out.open
    } else apply(fitLayout(w, sidebarSide(), { ...rightPanel }, changed, mainMin))
  }
  function apply(out: { left: Side; right: Side }) {
    collapsed.value = !out.left.open
    width.value = out.left.width
    rightPanel.open = out.right.open
    rightPanel.width = out.right.width
  }
  watch(width, () => fit('left'))
  watch(collapsed, (now) => {
    if (!now) fit('left')
  })
  watch(
    () => rightPanel.width,
    () => fit('right'),
  )
  watch(
    () => rightPanel.open,
    (open) => {
      if (open) fit('right')
    },
  )
  watch(mainMinWidth, (now, before) => {
    if (now > before) fit(null)
  })
  const onResize = () => fit(null)
  window.addEventListener('resize', onResize)
  onScopeDispose(() => window.removeEventListener('resize', onResize))

  startFilePanel()
  // After the lists kept are back: the page loaded is fitted on mount.
  watch(severalPanes, (several) => {
    if (several) fit('right')
    else apply(fitLastList(window.innerWidth, sidebarSide(), { ...rightPanel }, mainMinWidth()))
  })
  startTrashView()
  startTransfersView(router)
  return reactive({ width, collapsed, columns, fit })
}
