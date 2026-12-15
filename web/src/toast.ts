// A short notice at the top of the page that goes by itself (PRD-35: this computer was updated).
// One at a time: a new one replaces the one shown.
import { reactive } from 'vue'

export const TOAST_MS = 5000

export const toastState = reactive({ text: null as string | null })

let timer: ReturnType<typeof setTimeout> | undefined

export function showToast(text: string): void {
  clearTimeout(timer)
  toastState.text = text
  timer = setTimeout(() => {
    timer = undefined
    toastState.text = null
  }, TOAST_MS)
}

export function hideToast(): void {
  clearTimeout(timer)
  timer = undefined
  toastState.text = null
}
