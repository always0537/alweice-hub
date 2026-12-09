// The color theme: `<html data-theme="monokai|light">`, kept in localStorage. The variables each
// theme sets are in style.css.
import { ref, watch, type Ref } from 'vue'

export type Theme = 'monokai' | 'light'

const STORAGE_KEY = 'alweice-hub-theme'

/** The saved theme; monokai when none is saved or storage can't be read. */
function readSaved(): Theme {
  try {
    return localStorage.getItem(STORAGE_KEY) === 'light' ? 'light' : 'monokai'
  } catch {
    return 'monokai'
  }
}

function apply(theme: Theme) {
  document.documentElement.dataset.theme = theme
}

const theme = ref<Theme>('monokai')

watch(
  theme,
  (value) => {
    apply(value)
    try {
      localStorage.setItem(STORAGE_KEY, value)
    } catch {
      // Storage unavailable (private mode, quota): the theme lasts until the page closes.
    }
  },
  { flush: 'sync' },
)

/** Sets `data-theme` from what was saved. main.ts calls it before mounting the app, so the first
 *  paint already has the right colors (an inline script would be blocked by the CSP). */
export function initTheme(): void {
  theme.value = readSaved()
  apply(theme.value)
}

/** The current theme, shared by every caller; setting it applies and saves it. */
export function useTheme(): Ref<Theme> {
  return theme
}
