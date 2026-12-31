import { onBeforeUnmount, ref, watch } from 'vue'
import type { MachineId } from '../api'
import { DRAFT_SAVE_MS, loadDraft, saveDraft } from '../draft'
import { session } from '../session'
import { isTerminalGone, terminalDraftKey } from '../terminals'

export function useTypedCommand(machine: MachineId, id: string) {
  const key = terminalDraftKey(machine, id)
  const text = ref(loadDraft(key) ?? '')
  let kept = text.value
  let timer: ReturnType<typeof setTimeout> | undefined

  function keep(): void {
    clearTimeout(timer)
    if (text.value === kept || !session.signedIn || isTerminalGone(machine, id)) return
    saveDraft(key, text.value)
    kept = text.value
  }

  function clear(): void {
    text.value = ''
    keep()
  }

  watch(text, () => {
    clearTimeout(timer)
    timer = setTimeout(keep, DRAFT_SAVE_MS)
  })
  window.addEventListener('pagehide', keep)
  onBeforeUnmount(() => {
    keep()
    window.removeEventListener('pagehide', keep)
  })

  return { text, clear }
}
