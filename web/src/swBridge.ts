import { getCurrentScope, onScopeDispose, ref, watch } from 'vue'
import type { RouteLocationNormalizedLoaded, Router } from 'vue-router'
import type { MachineId } from './api'
import { openTransfers, transfersView } from './files/transfersView'
import { lockState } from './lock'
import { machinesState } from './machines'
import { noticeTag, sessionPath } from './paths'
import { readSchedules, scheduleOf, schedulesState } from './schedules'
import { selectedMachine, selectedSessionId } from './selected'
import { session } from './session'
import { isShown, reloadSessions, sessionsOf, shownSessions } from './sessions'
import { openPlugins, openSchedule } from './ui'
import { me } from './windows/me'
import { isViewShown, showRight } from './workspace/rightView'
import { closeGoneSession, tabKey, tabs } from './workspace/tabs'

interface AskedSchedule {
  id: string
  readsBefore: number
}

const askedSchedule = ref<AskedSchedule | null>(null)

let registered: Promise<ServiceWorkerRegistration | null> = Promise.resolve(null)

function container(): ServiceWorkerContainer | undefined {
  return (navigator as { serviceWorker?: ServiceWorkerContainer }).serviceWorker
}

export function registerServiceWorker(): void {
  const sw = container()
  if (!globalThis.isSecureContext || sw === undefined) {
    registered = Promise.resolve(null)
    return
  }
  registered = sw.register('/sw.js', { scope: '/' }).catch(() => null)
}

export function registration(): Promise<ServiceWorkerRegistration | null> {
  return registered
}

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
    const data = e.data as {
      type?: unknown
      session?: unknown
      machine?: unknown
      schedule?: unknown
    } | null
    if (typeof data !== 'object' || data === null) return
    if (data.type === 'alweice-viewing-transfers?') {
      e.ports[0]?.postMessage({
        viewing:
          document.visibilityState === 'visible' &&
          transfersView.open &&
          isViewShown('files') &&
          !lockState.locked,
      })
      return
    }
    if (data.type === 'alweice-open-transfers') {
      showRight('files')
      openTransfers()
      return
    }
    const machine: MachineId = typeof data.machine === 'string' ? data.machine : 'local'
    if (data.type === 'alweice-open-plugins') {
      if (session.phase !== 'ready' || session.signedIn) openPlugins(machine)
      return
    }
    if (data.type === 'alweice-open-schedule') {
      askForSchedule(data.schedule)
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
  // Messages wait in a queue until this is called; only `onmessage` starts them by itself.
  sw.startMessages()
  if (getCurrentScope()) onScopeDispose(() => sw.removeEventListener('message', onMessage))
}

function settleFromNotification(router: Router): void {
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

function askForSchedule(id: unknown): void {
  const isMain = me.value?.main ?? true
  const isSignedOut = session.phase === 'ready' && !session.signedIn
  if (typeof id !== 'string' || !isMain || isSignedOut) return
  askedSchedule.value = { id, readsBefore: schedulesState.reads }
}

function lookForAsked(): 'listed' | 'unknown' | 'gone' | null {
  const asked = askedSchedule.value
  if (asked === null || schedulesState.list === null) return null
  if (scheduleOf(asked.id) !== null) return 'listed'
  return schedulesState.reads > asked.readsBefore ? 'gone' : 'unknown'
}

function openAskedSchedule(router: Router): void {
  watch(
    () =>
      session.phase === 'ready' &&
      session.signedIn &&
      'schedule' in router.currentRoute.value.query,
    async (asked) => {
      if (!asked) return
      const route = router.currentRoute.value
      const { schedule, ...query } = route.query
      await router.replace({ path: route.path, query, hash: route.hash })
      askForSchedule(schedule)
    },
    { immediate: true },
  )
  watch([lookForAsked, askedSchedule], ([found]) => {
    if (found === null) return
    if (found === 'unknown') {
      if (!schedulesState.isReading) void readSchedules()
      return
    }
    const { id } = askedSchedule.value!
    askedSchedule.value = null
    if (found === 'listed') openSchedule(id)
  })
}

async function closeNotices(tag: string): Promise<void> {
  try {
    const reg = await registration()
    if (reg === null) return
    for (const notice of await reg.getNotifications({ tag })) notice.close()
  } catch {
  }
}

function closeNoticesOnOpen(): void {
  watch(
    () => shownSessions.value.map((s) => noticeTag(s.machine, s.id)),
    (tags, before = []) => {
      for (const tag of tags) if (!before.includes(tag)) void closeNotices(tag)
    },
    { immediate: true },
  )
}

export function startSwBridge(router: Router): void {
  const sw = container()
  if (sw !== undefined) listen(router, sw)
  settleFromNotification(router)
  openAskedPlugins(router)
  openAskedSchedule(router)
  closeNoticesOnOpen()
}
