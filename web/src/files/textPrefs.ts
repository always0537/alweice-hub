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
    // Storage throws when it is full, or not allowed (private mode).
  }
}

export function resetTextPrefs(): void {
  read = false
  textPrefs.wrap = false
}
