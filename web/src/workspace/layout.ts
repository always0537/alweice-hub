// The three areas of the workspace (PRD-37): the sidebar on the left, the main area with the tabs,
// and the files panel on the right. Here is the files panel's state (kept in localStorage, not
// cleared on signing out: it holds no file names) and the rule that keeps the main area
// wide enough (`mainMinWidth` in sides.ts). On a narrow screen the panel is a drawer (`ui.rightDrawer`) instead.
import { computed, nextTick, reactive, ref, watch } from 'vue'
import { setRightDrawer, ui } from '../ui'
import { detached } from '../windows/me'

export const RIGHT_PANEL_WIDTH = { min: 220, max: 480, initial: 280 }
/** The least width of the main area while it is not split. */
export const MAIN_MIN_WIDTH = 480
/** Up to this width the screen is narrow; `--breakpoint-md` in src/style.css is one more. */
export const NARROW_MAX = 767
/**
 * From this width on a part of the main area is laid out as a wide one. The same width as in the
 * `part-narrow` and `part-wide` variants in src/style.css: change both.
 */
export const PART_WIDE_MIN = NARROW_MAX + 1

export type Side = { open: boolean; width: number }

const STORAGE_KEY = 'alweice-hub-right-panel'

/** `w` as the width a file list can have. */
export const clampWidth = (w: number) =>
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

/** The most the files panel can take beside the main area on a wide screen; sides.ts keeps it. */
export const filesRoom = ref(Infinity)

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

/** A detached window is laid out as a wide one, however narrow it is (PRD-42 decision 18). */
const narrow = () => !detached.value && window.innerWidth <= NARROW_MAX

// `window.innerWidth` is not reactive: bumped on every resize so what depends on it reads it again.
const resized = ref(0)
window.addEventListener('resize', () => resized.value++)

/** The window's width, read again on every resize. */
export function windowWidth(): number {
  void resized.value
  return window.innerWidth
}

/** Whether the screen is narrow, read again on every resize. */
export const narrowScreen = computed(() => {
  void resized.value
  return narrow()
})

/**
 * The files panel shows: open on a wide screen, or its drawer open on a narrow one. A detached
 * window has none, and leaves the main one's as it is.
 */
export const rightPanelShown = computed(() => {
  void resized.value
  if (detached.value) return false
  return narrow() ? ui.rightDrawer : rightPanel.open
})

export function openRightPanel(): void {
  if (detached.value) return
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
 * `mainMin` wide. `changed` is the side the user just opened or widened: the other side
 * gives way first, and if that is not enough the changed side is narrowed, but stays open. With `null` (the
 * window resized, or the page loaded) the right side closes first, then the left. Nothing is ever
 * opened here, and a narrow screen (drawers) is left as it is.
 */
export function fitLayout(
  w: number,
  left: Side,
  right: Side,
  changed: 'left' | 'right' | null,
  mainMin: number,
): { left: Side; right: Side } {
  const out = { left: { ...left }, right: { ...right } }
  if (w <= NARROW_MAX) return out
  const main = () =>
    w - (out.left.open ? out.left.width : 0) - (out.right.open ? out.right.width : 0)
  if (main() >= mainMin) return out
  if (changed === null) {
    out.right.open = false
    if (main() < mainMin) out.left.open = false
    return out
  }
  const mine = changed === 'left' ? out.left : out.right
  const other = changed === 'left' ? out.right : out.left
  other.open = false
  if (main() < mainMin) {
    mine.width = Math.max(RIGHT_PANEL_WIDTH.min, w - mainMin)
  }
  return out
}

/**
 * How wide the files panel is with its lists `columns` wide, side by side: all of them where they
 * fit beside the main area, else what is left there, and the panel scrolls sideways.
 */
export function listsWidth(w: number, left: Side, columns: number[], mainMin: number): number {
  const all = columns.reduce((sum, c) => sum + c, 0)
  const room = w - (left.open ? left.width : 0) - mainMin
  return Math.min(all, Math.max(RIGHT_PANEL_WIDTH.min, room))
}

/**
 * `fitLayout` while there are lists beside the main one: the files panel gives way first, so a
 * side closes only once less than one narrow list would be left of it.
 */
export function fitLists(
  w: number,
  left: Side,
  open: boolean,
  changed: 'left' | 'right' | null,
  mainMin: number,
): { left: Side; open: boolean } {
  const out = fitLayout(w, left, { open, width: RIGHT_PANEL_WIDTH.min }, changed, mainMin)
  return { left: out.left, open: out.right.open }
}

/** The last list beside the main one closed: the main one narrows to fit, the sidebar stays. */
export function fitLastList(
  w: number,
  left: Side,
  main: Side,
  mainMin: number,
): { left: Side; right: Side } {
  if (!main.open || w <= NARROW_MAX) return { left: { ...left }, right: { ...main } }
  const width = listsWidth(w, left, [main.width], mainMin)
  return fitLayout(w, left, { ...main, width }, null, mainMin)
}

/**
 * Moves the focus to the content of the current part, once it is drawn. Already in there, it stays: a
 * conversation with a draft takes it to its input.
 */
export function focusContent(): void {
  void nextTick(() => {
    const content = document.querySelector<HTMLElement>('[data-current] [data-part-content]')
    if (!content?.contains(document.activeElement)) content?.focus()
  })
}

/**
 * Moves the focus to the button of the current tab of the current part, once it is drawn; to the
 * content when there is none: no tab, or a narrow screen.
 */
export function focusCurrentTab(): void {
  void nextTick(() => {
    const box = document.querySelector('[data-current]')?.closest('[data-part-box]')
    const button = box?.querySelector<HTMLElement>('[data-key][aria-current=page]')
    if (button) button.focus()
    else focusContent()
  })
}
