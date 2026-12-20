// Whether text files wrap their long lines (PRD-37 decision 54): one choice for every text tab,
// kept in this browser. A layout choice with no file in it, so signing out keeps it. Read from
// storage the first time it is asked for, not when the module loads.
import { reactive } from 'vue'

export const TEXT_WRAP_KEY = 'alweice-hub-text-wrap'

export const textPrefs = reactive({ wrap: false })
let read = false

export function useWrap(): { readonly wrap: boolean } {
  if (!read) {
    read = true
    let saved: unknown = null
    try {
      saved = JSON.parse(localStorage.getItem(TEXT_WRAP_KEY) ?? 'null')
    } catch {
      saved = null
    }
    textPrefs.wrap = saved === true
  }
  return textPrefs
}

export function setWrap(on: boolean): void {
  useWrap()
  textPrefs.wrap = on
  try {
    localStorage.setItem(TEXT_WRAP_KEY, JSON.stringify(on))
  } catch {
    // Storage unavailable (private mode, quota): the choice lasts until the page closes.
  }
}

/** For tests: forgets what was read, so the next use reads storage again. */
export function resetTextPrefs(): void {
  read = false
  textPrefs.wrap = false
}
