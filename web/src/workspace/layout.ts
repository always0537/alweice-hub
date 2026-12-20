// The three areas of the workspace (PRD-37): the sidebar on the left, the main area with the tabs,
// and the files panel on the right. Here is the files panel's state (kept in localStorage, not
// cleared on signing out: it holds no file names) and the rule that keeps the main area at least
// `MAIN_MIN_WIDTH` wide. On a narrow screen the panel is a drawer (`ui.rightDrawer`) instead.
import { computed, nextTick, reactive, ref, watch } from 'vue'
import { setRightDrawer, ui } from '../ui'

export const RIGHT_PANEL_WIDTH = { min: 220, max: 480, initial: 280 }
export const MAIN_MIN_WIDTH = 480
/** Up to this width the screen is narrow (Tailwind's `md` starts at 768px). */
export const NARROW_MAX = 767

export type Side = { open: boolean; width: number }

const STORAGE_KEY = 'alweice-hub-right-panel'

const clampWidth = (w: number) =>
  Math.round(Math.min(RIGHT_PANEL_WIDTH.max, Math.max(RIGHT_PANEL_WIDTH.min, w)))

function readSaved(): Side {
  try {
    const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}') as {
      width?: unknown
      open?: unknown
    }
    return {
      open: saved.open === true,
      width: typeof saved.width === 'number' ? clampWidth(saved.width) : RIGHT_PANEL_WIDTH.initial,
    }
  } catch {
    return { open: false, width: RIGHT_PANEL_WIDTH.initial }
  }
}

/** The files panel on a wide screen: whether it is open, and its width. */
export const rightPanel = reactive<Side>(readSaved())

watch(
  () => ({ width: rightPanel.width, open: rightPanel.open }),
  (now) => {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(now))
    } catch {
      // Storage unavailable (private mode, quota): the layout lasts until the page closes.
    }
  },
  { flush: 'sync' },
)

/** Reads the panel's state again from localStorage, as a page that was just loaded (tests). */
export function resetRightPanel(): void {
  Object.assign(rightPanel, readSaved())
}

const narrow = () => window.innerWidth <= NARROW_MAX

// `window.innerWidth` is not reactive: bumped on every resize so `rightPanelShown` reads it again.
const resized = ref(0)
window.addEventListener('resize', () => resized.value++)

/** The files panel shows: open on a wide screen, or its drawer open on a narrow one. */
export const rightPanelShown = computed(() => {
  void resized.value
  return narrow() ? ui.rightDrawer : rightPanel.open
})

export function openRightPanel(): void {
  if (narrow()) setRightDrawer(true)
  else rightPanel.open = true
}

export function closeRightPanel(): void {
  rightPanel.open = false
  setRightDrawer(false)
}

export function toggleRightPanel(): void {
  if (narrow()) setRightDrawer(!ui.rightDrawer)
  else rightPanel.open = !rightPanel.open
}

/**
 * Where the two side columns end up for a window `w` px wide, keeping the main area at least
 * `MAIN_MIN_WIDTH` wide. `changed` is the side the user just opened or widened: the other side
 * gives way first, and if that is not enough the changed side is narrowed. With `null` (the
 * window resized, or the page loaded) the right side closes first, then the left. Nothing is ever
 * opened here, and a narrow screen (drawers) is left as it is.
 */
export function fitLayout(
  w: number,
  left: Side,
  right: Side,
  changed: 'left' | 'right' | null,
): { left: Side; right: Side } {
  const out = { left: { ...left }, right: { ...right } }
  if (w <= NARROW_MAX) return out
  const main = () =>
    w - (out.left.open ? out.left.width : 0) - (out.right.open ? out.right.width : 0)
  if (main() >= MAIN_MIN_WIDTH) return out
  if (changed === null) {
    out.right.open = false
    if (main() < MAIN_MIN_WIDTH) out.left.open = false
    return out
  }
  const mine = changed === 'left' ? out.left : out.right
  const other = changed === 'left' ? out.right : out.left
  other.open = false
  if (main() < MAIN_MIN_WIDTH) {
    mine.width = Math.max(RIGHT_PANEL_WIDTH.min, w - MAIN_MIN_WIDTH)
  }
  return out
}

/** Moves the focus to the main area's content, once it is drawn. */
export function focusContent(): void {
  void nextTick(() => document.getElementById('workspace-content')?.focus())
}
