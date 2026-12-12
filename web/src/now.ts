// A clock for what counts from the current time (countdowns, elapsed times): a ref moved to
// `Date.now()` every `intervalMs`, or not moved while `intervalMs` is null. Switched on, it is set
// to the current time at once, so it never shows a time from before it stopped. Call it in a
// component's setup: the timer is cleared when the component goes.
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
