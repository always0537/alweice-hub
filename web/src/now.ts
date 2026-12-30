import { getCurrentScope, onScopeDispose, ref, unref, watch, type MaybeRef, type Ref } from 'vue'

export function useNow(intervalMs: MaybeRef<number | null>): Ref<number> {
  const now = ref(Date.now())
  let tick: ReturnType<typeof setInterval> | undefined
  const stop = () => {
    if (tick !== undefined) clearInterval(tick)
    tick = undefined
  }
  watch(
    () => unref(intervalMs),
    (ms) => {
      stop()
      if (ms === null) return
      now.value = Date.now()
      tick = setInterval(() => (now.value = Date.now()), ms)
    },
    { immediate: true },
  )
  if (getCurrentScope()) onScopeDispose(stop)
  return now
}
