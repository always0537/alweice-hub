import { computed, nextTick, reactive, ref, watch } from 'vue'
import { setRightDrawer, ui } from '../ui'
import { detached } from '../windows/me'

export const RIGHT_PANEL_WIDTH = { min: 220, max: 480, initial: 280 }
export const MAIN_MIN_WIDTH = 480
/** One less than `--breakpoint-md` in src/style.css. */
export const NARROW_MAX = 767
/** The same as in `part-narrow` and `part-wide` in src/style.css. */
export const PART_WIDE_MIN = NARROW_MAX + 1

export type Side = { open: boolean; width: number }

const STORAGE_KEY = 'alweice-hub-right-panel'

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

export const rightPanel = reactive<Side>(readSaved())

export const filesRoom = ref(Infinity)

watch(
  () => ({ width: rightPanel.width, open: rightPanel.open }),
  (now) => {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(now))
    } catch {
      // Storage throws when it is full, or not allowed (private mode).
    }
  },
  { flush: 'sync' },
)

export function resetRightPanel(): void {
  Object.assign(rightPanel, readSaved())
}

const narrow = () => !detached.value && window.innerWidth <= NARROW_MAX

// `window.innerWidth` is not reactive.
const resized = ref(0)
window.addEventListener('resize', () => resized.value++)

export function windowWidth(): number {
  void resized.value
  return window.innerWidth
}

export const narrowScreen = computed(() => {
  void resized.value
  return narrow()
})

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

export function listsWidth(w: number, left: Side, columns: number[], mainMin: number): number {
  const all = columns.reduce((sum, c) => sum + c, 0)
  const room = w - (left.open ? left.width : 0) - mainMin
  return Math.min(all, Math.max(RIGHT_PANEL_WIDTH.min, room))
}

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

export function focusContent(): void {
  void nextTick(() => {
    const content = document.querySelector<HTMLElement>('[data-current] [data-part-content]')
    const focused = document.activeElement
    if (focused !== content && content?.contains(focused)) return
    const inner = content?.querySelector<HTMLElement>('[data-content-focus]')
    ;(inner ?? content)?.focus()
  })
}

export function focusCurrentTab(): void {
  void nextTick(() => {
    const box = document.querySelector('[data-current]')?.closest('[data-part-box]')
    const button = box?.querySelector<HTMLElement>('[data-key][aria-current=page]')
    if (button) button.focus()
    else focusContent()
  })
}
