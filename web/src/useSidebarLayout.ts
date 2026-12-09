// The sidebar's width and whether it is collapsed, kept in localStorage.
import { ref, watchEffect } from 'vue'

export const SIDEBAR_WIDTH = { min: 220, max: 480, initial: 280 }

const STORAGE_KEY = 'alweice-hub-sidebar'

export const clampWidth = (w: number) =>
  Math.round(Math.min(SIDEBAR_WIDTH.max, Math.max(SIDEBAR_WIDTH.min, w)))

function readSaved(): { width: number; collapsed: boolean } {
  try {
    const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}') as {
      width?: unknown
      collapsed?: unknown
    }
    return {
      width: typeof saved.width === 'number' ? clampWidth(saved.width) : SIDEBAR_WIDTH.initial,
      collapsed: saved.collapsed === true,
    }
  } catch {
    return { width: SIDEBAR_WIDTH.initial, collapsed: false }
  }
}

/** Desktop only: on narrow screens the sidebar is a drawer. */
export function useSidebarLayout() {
  const saved = readSaved()
  const width = ref(saved.width)
  const collapsed = ref(saved.collapsed)
  watchEffect(() => {
    try {
      localStorage.setItem(
        STORAGE_KEY,
        JSON.stringify({ width: width.value, collapsed: collapsed.value }),
      )
    } catch {
      // Storage unavailable (private mode, quota): the layout lasts until the page closes.
    }
  })
  return { width, collapsed }
}
