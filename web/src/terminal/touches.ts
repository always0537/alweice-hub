const HOLD_MS = 500
const MOVED_PX = 10

export interface TouchEvents {
  hold(x: number, y: number): void
  drag(x: number, y: number): void
  scroll(right: number, down: number): void
  isTapTaken(): boolean
}

export function followTouches(el: HTMLElement, on: TouchEvents): () => void {
  let state: 'none' | 'pressed' | 'scrolling' | 'holding' = 'none'
  let from = { x: 0, y: 0 }
  let holding: ReturnType<typeof setTimeout> | undefined

  function finish(): void {
    clearTimeout(holding)
    state = 'none'
  }

  function onStart(e: TouchEvent): void {
    finish()
    if (e.touches.length !== 1) return
    const { clientX: x, clientY: y } = e.touches[0]!
    from = { x, y }
    state = 'pressed'
    holding = setTimeout(() => {
      state = 'holding'
      on.hold(x, y)
    }, HOLD_MS)
  }

  function onMove(e: TouchEvent): void {
    if (state === 'none') return
    const { clientX: x, clientY: y } = e.touches[0]!
    if (state === 'pressed') {
      if (Math.hypot(x - from.x, y - from.y) < MOVED_PX) return
      clearTimeout(holding)
      state = 'scrolling'
    }
    if (e.cancelable) e.preventDefault()
    if (state === 'holding') {
      on.drag(x, y)
      return
    }
    on.scroll(from.x - x, from.y - y)
    from = { x, y }
  }

  function onEnd(e: TouchEvent): void {
    const isTaken = state === 'holding' || (state === 'pressed' && on.isTapTaken())
    finish()
    if (isTaken) e.preventDefault()
  }

  function onMenu(e: Event): void {
    if (state === 'none') return
    e.preventDefault()
    e.stopPropagation()
  }

  el.addEventListener('touchstart', onStart, { passive: true })
  el.addEventListener('touchmove', onMove, { passive: false })
  el.addEventListener('touchend', onEnd, { passive: false })
  el.addEventListener('touchcancel', finish)
  el.addEventListener('contextmenu', onMenu, true)
  return finish
}
