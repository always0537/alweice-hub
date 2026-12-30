import { ref, watch, type Ref } from 'vue'

export type Theme = 'monokai' | 'light'

const STORAGE_KEY = 'alweice-hub-theme'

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
    }
  },
  { flush: 'sync' },
)

/** Not an inline script in index.html: the CSP blocks those. */
export function initTheme(): void {
  theme.value = readSaved()
  apply(theme.value)
}

export function useTheme(): Ref<Theme> {
  return theme
}
