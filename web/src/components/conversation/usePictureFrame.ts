// One mount of a picture's iframe (PRD-24 I5), wired to the rules in `picture.ts`: its own token
// and `src`, the messages of that frame only (listened to on `window`), its `load` events, the
// ping after each of them and the wait for the `ready` that answers it, and its height through a
// HeightGovernor. A frame that navigated is put away by the caller (`onNavigated`); the listener
// and timers are gone before that, so nothing of the old frame is heard again. A frame can only
// be mounted once: a new mount is a new call, with a new token.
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
  /** The picture's id. */
  id: string
  /** The machine the picture is on (PRD-33); this one unless given. */
  machine?: MachineId
  /** The iframe, once mounted. */
  frame: Ref<HTMLIFrameElement | null>
  /** The highest height the frame may get now (`Infinity` for none). */
  max: () => number
  /** Whether this is the enlarged view: only there does Escape in the picture close it. */
  enlarged: boolean
  /** This mount's `ready` came. */
  onReady: () => void
  /** A height to apply (already governed). */
  onHeight: (height: number) => void
  /** The page navigated away: the frame is to be taken off. */
  onNavigated: () => void
  /** Escape in the picture, in the enlarged view. */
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
   * Waits for the `ready` that answers the ping, up to the watch's deadline. A timer can fire a
   * little before `performance.now()` reaches the deadline, so it waits on until it has. A timer
   * that fires late (the main thread was busy) may be ahead of messages that came in before the
   * deadline and are still queued: it gives way to them for one more task before judging, so a
   * `ready` among them is handled first, and counted by when it came in.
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

  /** Applies a height kept back by the governor once it is allowed. */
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

  /** The iframe's `load` event. */
  function onLoad() {
    if (stopped) return
    watch.onLoad(now())
    check()
    if (stopped) return
    try {
      options.frame.value?.contentWindow?.postMessage(PING, '*')
    } catch {
      // A frame that cannot be posted to does not answer: the wait below sees it as navigated.
    }
    waitForReady()
  }

  window.addEventListener('message', onMessage)
  onBeforeUnmount(stop)

  return { src, ready, onLoad, stop }
}
