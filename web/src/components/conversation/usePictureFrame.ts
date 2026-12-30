import { onBeforeUnmount, ref, type Ref } from 'vue'
import { machinePath, type MachineId } from '../../api'
import {
  arrivedAt,
  closesView,
  HeightGovernor,
  NavigationWatch,
  newToken,
  PING,
  readMessage,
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
  let stopped = false

  function stop() {
    if (stopped) return
    stopped = true
    window.removeEventListener('message', onMessage)
    clearTimeout(readyTimer)
    clearTimeout(heightTimer)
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
    watch.onLoad(now())
    check()
    if (stopped) return
    try {
      options.frame.value?.contentWindow?.postMessage(PING, '*')
    } catch {
    }
    waitForReady()
  }

  window.addEventListener('message', onMessage)
  onBeforeUnmount(stop)

  return { src, ready, onLoad, stop }
}
