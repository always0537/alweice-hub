import { ref, watchEffect } from 'vue';

export type Theme = 'monokai' | 'light';

const STORAGE_KEY = 'alweice-agent-hub-theme';

function readInitialTheme(): Theme {
  try {
    return localStorage.getItem(STORAGE_KEY) === 'light' ? 'light' : 'monokai';
  } catch {
    return 'monokai';
  }
}

export function useTheme() {
  const theme = ref<Theme>(readInitialTheme());
  watchEffect(() => {
    document.documentElement.dataset.theme = theme.value;
    try {
      localStorage.setItem(STORAGE_KEY, theme.value);
    } catch {
      // storage unavailable
    }
  });
  return theme;
}
