import { onScopeDispose, readonly, ref, type Ref, watch } from 'vue'

const SLOW_MS = 300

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
