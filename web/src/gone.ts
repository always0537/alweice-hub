import { computed, ref, shallowRef, watch } from 'vue'
import type { Router } from 'vue-router'

export const goneNoticeAt = ref<string | null>(null)

const tracked = shallowRef<Router | null>(null)
let askedOn: string | null = null

export function showGoneAt(path: string): void {
  goneNoticeAt.value = path
  askedOn = tracked.value?.currentRoute.value.fullPath ?? null
}

export const conversationGone = computed(
  () =>
    goneNoticeAt.value !== null &&
    tracked.value !== null &&
    tracked.value.currentRoute.value.fullPath === goneNoticeAt.value,
)

export function trackGone(router: Router): void {
  goneNoticeAt.value = null
  askedOn = null
  tracked.value = router
  watch(
    () => router.currentRoute.value.fullPath,
    (path) => {
      if (path === goneNoticeAt.value) askedOn = null
      else if (path !== askedOn) goneNoticeAt.value = null
    },
  )
}
