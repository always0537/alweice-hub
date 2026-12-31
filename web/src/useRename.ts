import { nextTick, onScopeDispose, ref, watch, type WatchStopHandle } from 'vue'
import { ApiError, renameSession, Unreachable, type MachineId } from './api'
import { sessionsOf } from './sessions'

export interface Names {
  now(id: string, m: MachineId): string | undefined
  save(id: string, name: string, m: MachineId): Promise<string>
}

const sessionNames: Names = {
  now: (id, m) => sessionsOf(m).sessions?.find((s) => s.id === id)?.title,
  save: async (id, title, m) => (await renameSession(id, title, m)).title,
}

export function useRename(
  id: () => string,
  back: () => HTMLElement | null,
  machine: () => MachineId = () => 'local',
  names: () => Names | undefined = () => undefined,
) {
  const editing = ref(false)
  const busy = ref(false)
  const error = ref('')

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

  function reset() {
    round++
    stop()
    error.value = ''
  }

  async function save(title: string) {
    const sid = id()
    const m = machine()
    const mine = ++round
    const { now: nameNow, save: saveName } = names() ?? sessionNames
    const titleNow = () => nameNow(sid, m)
    const sent = titleNow()
    busy.value = true
    let saved: string
    try {
      saved = await saveName(sid, title, m)
    } catch (e) {
      if (mine !== round) return
      close()
      if (e instanceof ApiError) error.value = e.message
      else if (!(e instanceof Unreachable)) throw e
      return
    }
    if (mine !== round) return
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
