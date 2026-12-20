// "That conversation no longer exists.": said where the page lands because the conversation it
// was going to is gone, until the address moves on (PRD-27 decision 19). Coming back from the
// lock and opening a conversation from a notification (swBridge.ts) both go through
// `closeGoneSession` (workspace/tabs.ts): its tab closes and the page lands on the tab next to
// it, the tab current before or `/`; `showGoneAt(<there>)`, then `router.replace(<there>)`.

import { computed, ref, shallowRef, watch } from 'vue'
import type { Router } from 'vue-router'

/** The address the notice is shown on; `null` when there is no notice. */
export const goneNoticeAt = ref<string | null>(null)

// The router `trackGone` follows; `null` until App is set up.
const tracked = shallowRef<Router | null>(null)
// The address the notice was asked on, until the page gets to `goneNoticeAt`. The watch below
// may hear of arriving there only after the notice was asked (a watch made before App's, like
// swBridge's, runs first), and that is not moving on.
let askedOn: string | null = null

/** Shows the notice once the address is `path` (go there right after). */
export function showGoneAt(path: string): void {
  goneNoticeAt.value = path
  askedOn = tracked.value?.currentRoute.value.fullPath ?? null
}

/** Whether the notice shows now: it was asked for this very address. */
export const conversationGone = computed(
  () =>
    goneNoticeAt.value !== null &&
    tracked.value !== null &&
    tracked.value.currentRoute.value.fullPath === goneNoticeAt.value,
)

/**
 * Starts from no notice and drops it once the address moves on. App calls it in its setup, so
 * the watch ends with App and every mounted App starts clean.
 */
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
