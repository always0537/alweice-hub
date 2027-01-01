import { onBeforeUnmount, ref, type Ref } from 'vue'
import { machinePath, type MachineId } from '../../api'
import {
  arrivedAt,
  ASK_AGAIN_MS,
  closesView,
  HeightGovernor,
  LOADING_TEXT_MS,
  NavigationWatch,
  newToken,
  PING,
  readMessage,
  SLOW_LOAD_MS,
} from './picture'

export interface PictureFrameOptions {
  id: string
  machine?: MachineId
  frame: Ref<HTMLIFrameElement | null>
  max: () => number
  enlarged: boolean
  onReady: () => void
  onHeight: (height: number) => void
  onNavigated: () => void
  onClose?: () => void
}

export function useLoadingText(): Ref<boolean> {
  const due = ref(false)
  const timer = setTimeout(() => (due.value = true), LOADING_TEXT_MS)
  onBeforeUnmount(() => clearTimeout(timer))
  return due
}

export function usePictureFrame(options: PictureFrameOptions) {
  const token = newToken()
  const path = `/api/pictures/${encodeURIComponent(options.id)}/view?t=${token}`
  const src = machinePath(options.machine ?? 'local', path)
  const ready = ref(false)
  const now = () => performance.now()
  const watch = new NavigationWatch()
  const governor = new HeightGovernor(options.max, now)
  let readyTimer: ReturnType<typeof setTimeout> | undefined
  let heightTimer: ReturnType<typeof setTimeout> | undefined
  let askTimer: ReturnType<typeof setTimeout> | undefined
  let stopped = false

  function stop() {
    if (stopped) return
    stopped = true
    window.removeEventListener('message', onMessage)
    clearTimeout(readyTimer)
    clearTimeout(heightTimer)
    clearTimeout(askTimer)
  }

  function ping() {
    try {
      options.frame.value?.contentWindow?.postMessage(PING, '*')
    } catch {
    }
  }

  function askWhileLoading() {
    watch.onAsk(now())
    ping()
    askTimer = setTimeout(askWhileLoading, ASK_AGAIN_MS)
  }

  function check() {
    if (stopped || watch.check(now()) !== 'navigated') return
    stop()
    options.onNavigated()
  }

  /**
   * A timer can fire a little before `performance.now()` reaches the deadline. One that fires late
   * may be ahead of messages that came in before it: it gives way to them for one more task.
   */
  function waitForReady() {
    clearTimeout(readyTimer)
    const deadline = watch.deadline()
    if (stopped || deadline === null) return
    const judge = () => {
      check()
      waitForReady()
    }
    readyTimer = setTimeout(
      () => {
        if (now() > deadline) readyTimer = setTimeout(judge, 0)
        else judge()
      },
      Math.max(0, deadline - now()),
    )
  }

  function later() {
    clearTimeout(heightTimer)
    const due = governor.due()
    if (due === null) return
    heightTimer = setTimeout(
      () => {
        if (stopped) return
        const h = governor.flush()
        if (h !== null) options.onHeight(h)
        later()
      },
      Math.max(0, due - now()),
    )
  }

  function onMessage(e: MessageEvent) {
    if (stopped) return
    const message = readMessage(e, options.frame.value?.contentWindow, token)
    if (message === null) return
    if (message.kind === 'ready') {
      if (!watch.onReady(arrivedAt(e.timeStamp, now()))) return
      clearTimeout(readyTimer)
      clearTimeout(askTimer)
      if (!ready.value) {
        ready.value = true
        options.onReady()
      }
    } else if (message.kind === 'height') {
      const h = governor.offer(message.value)
      if (h !== null) options.onHeight(h)
      later()
    } else if (closesView(message, options.enlarged)) {
      options.onClose?.()
    }
  }

  function onLoad() {
    if (stopped) return
    clearTimeout(askTimer)
    watch.onLoad(now())
    check()
    if (stopped) return
    ping()
    waitForReady()
  }

  window.addEventListener('message', onMessage)
  askTimer = setTimeout(askWhileLoading, SLOW_LOAD_MS)
  onBeforeUnmount(stop)

  return { src, ready, onLoad, stop }
}
