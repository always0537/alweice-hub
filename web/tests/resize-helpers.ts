// What a browser does as the size of things changes, played by the test, as jsdom lays nothing out:
// `resized` tells every ResizeObserver once a test made the elements measure otherwise, `frame`
// draws the next frame.
import { vi } from 'vitest'

export function fakeResizes() {
  const observers = new Set<{ targets: Set<Element>; report: () => void }>()
  class FakeResizeObserver {
    readonly targets = new Set<Element>()
    constructor(private readonly callback: ResizeObserverCallback) {
      observers.add(this)
    }
    observe(el: Element) {
      this.targets.add(el)
    }
    unobserve(el: Element) {
      this.targets.delete(el)
    }
    disconnect() {
      this.targets.clear()
    }
    report() {
      if (this.targets.size === 0) return
      const entries = [...this.targets].map((target) => ({ target }))
      this.callback(
        entries as unknown as ResizeObserverEntry[],
        this as unknown as ResizeObserver,
      )
    }
  }
  vi.stubGlobal('ResizeObserver', FakeResizeObserver)
  const frames = new Map<number, FrameRequestCallback>()
  let last = 0
  vi.stubGlobal('requestAnimationFrame', (fn: FrameRequestCallback) => {
    frames.set(++last, fn)
    return last
  })
  vi.stubGlobal('cancelAnimationFrame', (id: number) => frames.delete(id))
  return {
    resized: () => [...observers].forEach((o) => o.report()),
    frame() {
      const now = [...frames.values()]
      frames.clear()
      for (const fn of now) fn(performance.now())
    },
  }
}
