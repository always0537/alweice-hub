import { onBeforeUnmount, ref } from 'vue'

export type CopyState = 'idle' | 'copied' | 'failed'

export const COPY_RESET_MS = 2000

/** False when it cannot: there is no clipboard outside a secure context. */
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
