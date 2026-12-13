// The page's side of the service worker (PRD-25, sw/handlers.ts has the worker's side). It
// registers /sw.js and answers the worker over the page's `navigator.serviceWorker`:
//
// - `{ type: 'alweice-viewing?', session }`, with a port: whether this tab is looking at that
//   conversation right now (`openId`: in front, not locked, on its address), so the worker does
//   not show a notice for it (ADR-25-3). The answer goes back on the port.
// - `{ type: 'alweice-open', session }`: a notice for that conversation was clicked; the tab goes
//   to it, `?from=notification` added (DESIGN-25 I8).
//
// Only messages from this address's own /sw.js count. An address with `?from=notification`
// (from `alweice-open`, or a window the worker opened) is settled once the list is there and the
// page is not locked: the query goes if the conversation is on the list (read again once when it
// is not), otherwise the page goes to / saying the conversation is gone, as when coming back
// from the lock (gone.ts). And a conversation that opens takes its notices on this device away
// (PRD-25 decision 21).

import { getCurrentScope, onScopeDispose, watch } from 'vue'
import type { RouteLocationNormalizedLoaded, Router } from 'vue-router'
import { showGoneAt } from './gone'
import { lockState } from './lock'
import { selectedSessionId } from './selected'
import { openId, reloadSessions, sessionsState } from './sessions'

let registered: Promise<ServiceWorkerRegistration | null> = Promise.resolve(null)

/** The page's service worker container; `undefined` where there is none (jsdom, plain http). */
function container(): ServiceWorkerContainer | undefined {
  return (navigator as { serviceWorker?: ServiceWorkerContainer }).serviceWorker
}

/**
 * Registers /sw.js for the whole address, where the browser allows service workers (a secure
 * address). Quietly does without when it cannot: a dev server has no /sw.js.
 */
export function registerServiceWorker(): void {
  const sw = container()
  if (!globalThis.isSecureContext || sw === undefined) {
    registered = Promise.resolve(null)
    return
  }
  registered = sw.register('/sw.js', { scope: '/' }).catch(() => null)
}

/** The registration `registerServiceWorker` made; `null` when there is none. */
export function registration(): Promise<ServiceWorkerRegistration | null> {
  return registered
}

/** Whether a message's source is this address's own /sw.js. */
function fromOwnWorker(source: unknown): boolean {
  if (typeof source !== 'object' || source === null || !('scriptURL' in source)) return false
  try {
    const url = new URL(String(source.scriptURL))
    return url.origin === location.origin && url.pathname === '/sw.js'
  } catch {
    return false
  }
}

function listen(router: Router, sw: ServiceWorkerContainer): void {
  const onMessage = (e: MessageEvent) => {
    if (!fromOwnWorker(e.source)) return
    const data = e.data as { type?: unknown; session?: unknown } | null
    if (typeof data !== 'object' || data === null || typeof data.session !== 'string') return
    if (data.type === 'alweice-viewing?') {
      e.ports[0]?.postMessage({ viewing: openId.value === data.session })
    } else if (data.type === 'alweice-open') {
      void router.push(`/sessions/${encodeURIComponent(data.session)}?from=notification`)
    }
  }
  sw.addEventListener('message', onMessage)
  // Messages wait in a queue until this is called (they would start on their own only for
  // `onmessage`).
  sw.startMessages()
  if (getCurrentScope()) onScopeDispose(() => sw.removeEventListener('message', onMessage))
}

/**
 * Settles `?from=notification` once the list is there and the page is not locked. A
 * conversation not on the list is looked for once more in the list read again first: the tab a
 * click brings back may have been in the background with its events cut off, and its list may
 * not have a conversation started since.
 */
function settleFromNotification(router: Router): void {
  // The address whose list is being read again; the list arriving meanwhile decides nothing.
  let rereading: string | null = null
  const stripQuery = (route: RouteLocationNormalizedLoaded) => {
    const query = { ...route.query }
    delete query.from
    void router.replace({ path: route.path, query, hash: route.hash })
  }
  const isListed = (id: string) => sessionsState.sessions?.some((s) => s.id === id) ?? false
  watch(
    () => [router.currentRoute.value, sessionsState.sessions, lockState.locked] as const,
    ([route, list, locked]) => {
      if (route.query.from !== 'notification' || list === null || locked) return
      const id = selectedSessionId(route)
      if (id === null || isListed(id)) {
        stripQuery(route)
        return
      }
      if (rereading === route.fullPath) return
      rereading = route.fullPath
      void reloadSessions().finally(() => {
        if (rereading !== route.fullPath) return
        rereading = null
        const now = router.currentRoute.value
        // Moved on, or locked meanwhile (unlocking settles it again).
        if (now.fullPath !== route.fullPath || lockState.locked) return
        if (isListed(id)) {
          stripQuery(now)
          return
        }
        showGoneAt('/')
        void router.replace('/')
      })
    },
    { immediate: true },
  )
}

/** Takes away this device's notices of a conversation once it opens. */
function closeNoticesOnOpen(): void {
  watch(
    openId,
    async (id) => {
      if (id === null) return
      try {
        const reg = await registration()
        if (reg === null) return
        for (const notice of await reg.getNotifications({ tag: `session-${id}` })) notice.close()
      } catch {
        // Notifications are a nicety; the page goes on without them.
      }
    },
    { immediate: true },
  )
}

/**
 * Connects the page to its service worker: answers its questions, goes where a clicked notice
 * says, settles `?from=notification` and closes the notices of a conversation that opens. Where
 * there is no service worker only the last two run (`?from=notification` may still be on the
 * address). main.ts starts it once, after making the router; it stops with the effect scope it
 * was started in.
 */
export function startSwBridge(router: Router): void {
  const sw = container()
  if (sw !== undefined) listen(router, sw)
  settleFromNotification(router)
  closeNoticesOnOpen()
}
