// Renaming a conversation, for its sidebar card and the narrow top bar. A save keeps the field
// open and disabled until the core answers and the list shows the new name (its
// `session.updated`), so the old name never flashes back. The core's refusal shows until the next
// try; failing to reach the core (or a 5xx) shows nothing here, as the app already says so.
// Once the field closes the focus goes back to the button that opened it (`back`), unless it
// went somewhere else.
import { nextTick, onScopeDispose, ref, watch, type WatchStopHandle } from 'vue'
import { ApiError, renameSession, Unreachable, type MachineId } from './api'
import { sessionsOf } from './sessions'

/** Renames conversation `id` of machine `machine` (this one unless given). */
export function useRename(
  id: () => string,
  back: () => HTMLElement | null,
  machine: () => MachineId = () => 'local',
) {
  const editing = ref(false)
  const busy = ref(false)
  const error = ref('')

  // Each start or reset makes the saves before it stale.
  let round = 0
  let stopWaiting: WatchStopHandle | null = null

  function stop() {
    stopWaiting?.()
    stopWaiting = null
    editing.value = false
    busy.value = false
  }

  function close() {
    stop()
    void nextTick(() => {
      const active = document.activeElement
      if (!active || active === document.body) back()?.focus()
    })
  }

  function start() {
    if (busy.value) return
    round++
    error.value = ''
    editing.value = true
  }

  function cancel() {
    if (busy.value || !editing.value) return
    close()
  }

  /** Ends any rename and forgets its error, as when another conversation is shown. */
  function reset() {
    round++
    stop()
    error.value = ''
  }

  async function save(title: string) {
    const sid = id()
    const m = machine()
    const mine = ++round
    const titleNow = () => sessionsOf(m).sessions?.find((s) => s.id === sid)?.title
    const sent = titleNow()
    busy.value = true
    let saved: string
    try {
      saved = (await renameSession(sid, title, m)).title
    } catch (e) {
      if (mine !== round) return
      close()
      if (e instanceof ApiError) error.value = e.message
      // Unreachable: the app already says so.
      else if (!(e instanceof Unreachable)) throw e
      return
    }
    if (mine !== round) return
    // Done once the list has the saved name, or another one (the agent's came first), or no
    // longer has the conversation. The list may already have it: the event can come first.
    const done = (now: string | undefined) => now === undefined || now === saved || now !== sent
    if (done(titleNow())) close()
    else
      stopWaiting = watch(titleNow, (now) => {
        if (done(now)) close()
      })
  }

  onScopeDispose(stop)

  return { editing, busy, error, start, cancel, reset, save }
}
