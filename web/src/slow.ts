import { onScopeDispose, readonly, ref, type Ref, watch } from 'vue'

const SLOW_MS = 300

/**
 * Whether what `isWaiting` says goes on has done so for a while. Not said at once: most of it is
 * over before it could be read. Followed until the scope this is called in ends.
 */
export function useSlow(isWaiting: () => boolean): Readonly<Ref<boolean>> {
  const isSlow = ref(false)
  let timer: ReturnType<typeof setTimeout> | undefined
  watch(
    isWaiting,
    (is) => {
      clearTimeout(timer)
      isSlow.value = false
      if (is) timer = setTimeout(() => (isSlow.value = true), SLOW_MS)
    },
    { immediate: true },
  )
  onScopeDispose(() => clearTimeout(timer))
  return readonly(isSlow)
}
