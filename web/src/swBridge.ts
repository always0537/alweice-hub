// The page's side of the service worker (PRD-25, sw/handlers.ts has the worker's side). It
// registers /sw.js and answers the worker over the page's `navigator.serviceWorker`:
//
// - `{ type: 'alweice-viewing?', session, machine }`, with a port: whether this tab is looking at
//   that conversation of that machine right now (`shownSessions`: in front, not locked,
//   shown in any part), so the worker does not show a notice for it (ADR-25-3). The answer goes back on the
//   port.
// - `{ type: 'alweice-where?', session, machine }`, with a port: a notice was clicked, and the
//   worker picks the window it goes to (PRD-42 I9). Back goes whether any part of this window has
//   that conversation's tab, current or not, whether this is a main window, and its group; phones
//   and tablets, which have no groups, are main windows of the group ''. A locked window answers
//   too: this gives away no name or path. For a transfer's notice `session` is empty.
// - `{ type: 'alweice-open', session, machine }`: a notice for that conversation was clicked; the
//   tab goes to it, `?from=notification` added (DESIGN-25 I8).
//
// `machine` is `local` for this machine's conversations, or another machine's id (PRD-34); a
// message without one (from an older worker) is about this machine's.
//
// And about the transfers between machines (PRD-39 I15), neither naming a conversation:
//
// - `{ type: 'alweice-viewing-transfers?' }`, with a port: whether this tab shows the transfers
//   list right now (in front, the panel open on it, not locked); only that yes or no goes back.
// - `{ type: 'alweice-open-transfers' }`: a transfer's notice was clicked; the panel opens on the
//   list (already open, nothing moves).
//
// And about the plugins (PRD-67):
//
// - `{ type: 'alweice-open-plugins', machine }`: a notice about plugins was clicked; Settings opens
//   on that machine's. Locked, it is there after unlocking; signed out, nothing is kept.
//
// A window the worker opened for one has `?plugins=<machine>` instead, which goes once signed in. Any
// link can have it: it only opens the page, and a machine that is not on the list is this one
// (Settings.vue).
//
// Only messages from this address's own /sw.js count. An address with `?from=notification`
// (from `alweice-open`, or a window the worker opened) is settled once that machine's list is
// there and the page is not locked: the query goes if the conversation is on the list (read again
// once when it is not), otherwise its tab closes and the page goes back to the tab current before
// (`closeGoneSession`), saying the conversation is gone, as when coming back from the lock
// (gone.ts). Another machine's conversation waits for the machines to be
// read first, and a machine not (or no longer) among them counts as the conversation being gone.
// And a conversation that opens takes its notices on this device away (PRD-25 decision 21).

import { getCurrentScope, onScopeDispose, watch } from 'vue'
import type { RouteLocationNormalizedLoaded, Router } from 'vue-router'
import type { MachineId } from './api'
import { openTransfers, transfersView } from './files/transfersView'
import { lockState } from './lock'
import { machinesState } from './machines'
import { noticeTag, sessionPath } from './paths'
import { selectedMachine, selectedSessionId } from './selected'
import { session } from './session'
import { isShown, reloadSessions, sessionsOf, shownSessions } from './sessions'
import { openPlugins } from './ui'
import { me } from './windows/me'
import { openRightPanel, rightPanelShown } from './workspace/layout'
import { closeGoneSession, tabKey, tabs } from './workspace/tabs'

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
    const data = e.data as { type?: unknown; session?: unknown; machine?: unknown } | null
    if (typeof data !== 'object' || data === null) return
    if (data.type === 'alweice-viewing-transfers?') {
      e.ports[0]?.postMessage({
        viewing:
          document.visibilityState === 'visible' &&
          transfersView.open &&
          rightPanelShown.value &&
          !lockState.locked,
      })
      return
    }
    if (data.type === 'alweice-open-transfers') {
      openRightPanel()
      openTransfers()
      return
    }
    const machine: MachineId = typeof data.machine === 'string' ? data.machine : 'local'
    if (data.type === 'alweice-open-plugins') {
      // Opened on the sign-in page, it would come up by itself after signing in.
      if (session.phase !== 'ready' || session.signedIn) openPlugins(machine)
      return
    }
    if (typeof data.session !== 'string') return
    if (data.type === 'alweice-viewing?') {
      e.ports[0]?.postMessage({ viewing: isShown(machine, data.session) })
    } else if (data.type === 'alweice-where?') {
      const key = tabKey({ kind: 'session', machine, id: data.session })
      e.ports[0]?.postMessage({
        has: tabs.value.some((t) => tabKey(t) === key),
        main: me.value?.main ?? true,
        group: me.value?.group ?? '',
      })
    } else if (data.type === 'alweice-open') {
      void router.push(`${sessionPath(machine, data.session)}?from=notification`)
    }
  }
  sw.addEventListener('message', onMessage)
  // Messages wait in a queue until this is called (they would start on their own only for
  // `onmessage`).
  sw.startMessages()
  if (getCurrentScope()) onScopeDispose(() => sw.removeEventListener('message', onMessage))
}

/**
 * Settles `?from=notification` once the conversation's machine's list is there and the page is
 * not locked. A conversation not on the list is looked for once more in that list read again
 * first: the tab a click brings back may have been in the background with its events cut off,
 * and its list may not have a conversation started since.
 *
 * Another machine's conversation is settled only once the machines are read (before that every
 * other machine looks gone), and a machine not among them is gone at once: its list never comes.
 * This machine's conversation does not wait for the machines, which may never be read.
 */
function settleFromNotification(router: Router): void {
  // The address whose list is being read again; the list arriving meanwhile decides nothing.
  let rereading: string | null = null
  const stripQuery = (route: RouteLocationNormalizedLoaded) => {
    const query = { ...route.query }
    delete query.from
    void router.replace({ path: route.path, query, hash: route.hash })
  }
  const isListed = (m: MachineId, id: string) =>
    sessionsOf(m).sessions?.some((s) => s.id === id) ?? false
  watch(
    () => {
      const route = router.currentRoute.value
      const m = selectedMachine(route)
      const remote = m !== 'local'
      return [
        route,
        m,
        sessionsOf(m).sessions,
        lockState.locked,
        remote && machinesState.loaded,
        remote && machinesState.order.includes(m),
      ] as const
    },
    ([route, m, list, locked, loaded, known]) => {
      if (route.query.from !== 'notification' || locked) return
      if (m !== 'local') {
        if (!loaded) return
        if (!known) {
          closeGoneSession(router, m, selectedSessionId(route) ?? '', true)
          return
        }
      }
      if (list === null) return
      const id = selectedSessionId(route)
      if (id === null || isListed(m, id)) {
        stripQuery(route)
        return
      }
      if (rereading === route.fullPath) return
      rereading = route.fullPath
      void reloadSessions(m).finally(() => {
        if (rereading !== route.fullPath) return
        rereading = null
        const now = router.currentRoute.value
        // Moved on, or locked meanwhile (unlocking settles it again).
        if (now.fullPath !== route.fullPath || lockState.locked) return
        if (isListed(m, id)) {
          stripQuery(now)
          return
        }
        closeGoneSession(router, m, id, true)
      })
    },
    { immediate: true },
  )
}

/** Opens the plugins for `?plugins=<machine>` once signed in, locked or not; the query goes first. */
function openAskedPlugins(router: Router): void {
  watch(
    () =>
      session.phase === 'ready' &&
      session.signedIn &&
      'plugins' in router.currentRoute.value.query,
    async (asked) => {
      if (!asked) return
      const route = router.currentRoute.value
      const { plugins, ...query } = route.query
      await router.replace({ path: route.path, query, hash: route.hash })
      openPlugins(typeof plugins === 'string' && plugins !== '' ? plugins : 'local')
    },
    { immediate: true },
  )
}

async function closeNotices(tag: string): Promise<void> {
  try {
    const reg = await registration()
    if (reg === null) return
    for (const notice of await reg.getNotifications({ tag })) notice.close()
  } catch {
    // Notifications are a nicety; the page goes on without them.
  }
}

/** Takes away this device's notices of each conversation once it is shown. */
function closeNoticesOnOpen(): void {
  watch(
    () => shownSessions.value.map((s) => noticeTag(s.machine, s.id)),
    (tags, before = []) => {
      for (const tag of tags) if (!before.includes(tag)) void closeNotices(tag)
    },
    { immediate: true },
  )
}

/**
 * Connects the page to its service worker: answers its questions, goes where a clicked notice
 * says, settles `?from=notification` and `?plugins`, and closes the notices of a conversation that
 * opens. Where there is no service worker only the listening is left out (the address may still have
 * either). main.ts starts it once, after making the router; it stops with the effect scope it
 * was started in.
 */
export function startSwBridge(router: Router): void {
  const sw = container()
  if (sw !== undefined) listen(router, sw)
  settleFromNotification(router)
  openAskedPlugins(router)
  closeNoticesOnOpen()
}
