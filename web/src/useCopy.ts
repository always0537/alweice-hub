// Copying to the clipboard with feedback: the caller shows Copied or Couldn't copy, then Copy again.
import { onBeforeUnmount, ref } from 'vue'

export type CopyState = 'idle' | 'copied' | 'failed'

/** How long Copied or Couldn't copy stays before the label goes back to Copy. */
export const COPY_RESET_MS = 2000

/** Writes `text` to the clipboard; false when it can't (no clipboard outside a secure context,
 *  permission denied, ...). */
export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text)
    return true
  } catch {
    return false
  }
}

export function useCopy() {
  const state = ref<CopyState>('idle')
  let timer: ReturnType<typeof setTimeout> | undefined
  let gone = false

  onBeforeUnmount(() => {
    gone = true
    clearTimeout(timer)
  })

  async function copy(text: string) {
    const ok = await copyText(text)
    if (gone) return
    state.value = ok ? 'copied' : 'failed'
    clearTimeout(timer)
    timer = setTimeout(() => (state.value = 'idle'), COPY_RESET_MS)
  }

  return { state, copy }
}
