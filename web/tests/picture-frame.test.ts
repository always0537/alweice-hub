import { mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { computed } from 'vue'
import { machineKey } from '../src/components/conversation/machine'
import PictureFrame from '../src/components/conversation/PictureFrame.vue'
import { ASK_AGAIN_MS, PING, READY_WAIT_MS, SLOW_LOAD_MS } from '../src/components/conversation/picture'

// jsdom's `URL` does not resolve `file:` URLs.
const fs = (await import('node:fs' as string)) as {
  readFileSync(path: URL, encoding: 'utf8'): string
}
const { URL: FileUrl } = (await import('node:url' as string)) as { URL: typeof URL }
const frameJs = new FileUrl('../../crates/hub-sessions/src/pictures/frame.js', import.meta.url)

let wrapper: VueWrapper | undefined

function frame() {
  wrapper = mount(PictureFrame, {
    props: { id: 'p1', title: 'A picture', max: () => 800, enlarged: false, height: 160 },
    attachTo: document.body,
  })
  const iframe = wrapper.get('iframe').element as HTMLIFrameElement
  const win = iframe.contentWindow!
  const token = new URL(iframe.getAttribute('src')!, 'http://hub.test').searchParams.get('t')!
  const posted = vi.spyOn(win, 'postMessage').mockImplementation(() => {})
  const ready = (t = token) =>
    window.dispatchEvent(
      new MessageEvent('message', { data: { type: 'alweice-picture', ready: t }, source: win }),
    )
  const load = () => iframe.dispatchEvent(new Event('load'))
  return { wrapper, posted, ready, load }
}

describe('picture frame wiring', () => {
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] })
  })
  afterEach(() => {
    wrapper?.unmount()
    wrapper = undefined
    vi.useRealTimers()
    vi.restoreAllMocks()
  })

  it('a load pings the page and its answer keeps the frame', () => {
    const f = frame()
    expect(f.posted).not.toHaveBeenCalled()
    f.load()
    expect(f.posted).toHaveBeenCalledWith(PING, '*')
    f.ready()
    vi.advanceTimersByTime(READY_WAIT_MS * 3)
    expect(f.wrapper.emitted('ready')).toHaveLength(1)
    expect(f.wrapper.emitted('navigated')).toBeUndefined()
  })

  it('a ready before the load does not count', () => {
    const f = frame()
    f.ready()
    expect(f.wrapper.emitted('ready')).toBeUndefined()
    f.load()
    vi.advanceTimersByTime(READY_WAIT_MS - 1)
    expect(f.wrapper.emitted('navigated')).toBeUndefined()
    vi.advanceTimersByTime(1)
    expect(f.wrapper.emitted('navigated')).toHaveLength(1)
    expect(f.wrapper.emitted('ready')).toBeUndefined()
  })

  it('a page still loading after ten seconds is asked and shown', () => {
    expect(SLOW_LOAD_MS).toBe(10_000)
    expect(ASK_AGAIN_MS).toBe(1000)
    const f = frame()
    vi.advanceTimersByTime(9999)
    expect(f.posted).not.toHaveBeenCalled()
    vi.advanceTimersByTime(1)
    expect(f.posted.mock.calls).toEqual([[PING, '*']])
    expect(f.wrapper.emitted('ready')).toBeUndefined()
    vi.advanceTimersByTime(999)
    expect(f.posted).toHaveBeenCalledTimes(1)
    vi.advanceTimersByTime(1)
    expect(f.posted).toHaveBeenCalledTimes(2)
    vi.advanceTimersByTime(1000)
    expect(f.posted).toHaveBeenCalledTimes(3)
    f.ready()
    expect(f.wrapper.emitted('ready')).toHaveLength(1)
    vi.advanceTimersByTime(20_000)
    expect(f.posted).toHaveBeenCalledTimes(3)
    expect(f.wrapper.emitted('navigated')).toBeUndefined()
  })

  describe('a page shown early is still watched', () => {
    function shownEarly() {
      const f = frame()
      vi.advanceTimersByTime(SLOW_LOAD_MS)
      f.ready()
      expect(f.wrapper.emitted('ready')).toHaveLength(1)
      vi.advanceTimersByTime(5000)
      return f
    }

    it('only the answer to the question shows it', () => {
      const f = frame()
      vi.advanceTimersByTime(SLOW_LOAD_MS - 1)
      f.ready()
      vi.advanceTimersByTime(1)
      f.ready('B'.repeat(32))
      expect(f.wrapper.emitted('ready')).toBeUndefined()
      f.ready()
      expect(f.wrapper.emitted('ready')).toHaveLength(1)
    })

    it('a load that is answered keeps it', () => {
      const f = shownEarly()
      f.load()
      f.ready()
      vi.advanceTimersByTime(READY_WAIT_MS * 2)
      expect(f.wrapper.emitted('ready')).toHaveLength(1)
      expect(f.wrapper.emitted('navigated')).toBeUndefined()
    })

    it('a load that is not answered puts it away', () => {
      const f = shownEarly()
      f.load()
      vi.advanceTimersByTime(READY_WAIT_MS - 1)
      expect(f.wrapper.emitted('navigated')).toBeUndefined()
      vi.advanceTimersByTime(1)
      expect(f.wrapper.emitted('navigated')).toHaveLength(1)
    })

    it('a load ends the questions', () => {
      const f = frame()
      vi.advanceTimersByTime(SLOW_LOAD_MS - 1)
      f.load()
      f.ready()
      vi.advanceTimersByTime(5000)
      expect(f.posted).toHaveBeenCalledTimes(1)
    })

    it('a frame taken away asks no more', () => {
      const f = frame()
      vi.advanceTimersByTime(SLOW_LOAD_MS)
      expect(f.posted).toHaveBeenCalledTimes(1)
      f.wrapper.unmount()
      vi.advanceTimersByTime(5000)
      expect(f.posted).toHaveBeenCalledTimes(1)
    })
  })

  it('a wait that ends a little early by performance.now waits on', () => {
    // A timer may fire a fraction of a millisecond before performance.now says the time is up.
    vi.useRealTimers()
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    let at = 1000
    vi.spyOn(performance, 'now').mockImplementation(() => at)
    const f = frame()
    f.load()
    at = 1000 + READY_WAIT_MS - 0.1
    vi.advanceTimersByTime(READY_WAIT_MS)
    expect(f.wrapper.emitted('navigated')).toBeUndefined()
    at = 1000 + READY_WAIT_MS
    vi.advanceTimersByTime(1)
    expect(f.wrapper.emitted('navigated')).toHaveLength(1)
  })

  it("the page's script answers the ping with its ready", async () => {
    vi.useRealTimers()
    const iframe = document.createElement('iframe')
    document.body.append(iframe)
    const win = iframe.contentWindow!
    const got: unknown[] = []
    const listen = (e: MessageEvent) => got.push(e.data)
    window.addEventListener('message', listen)
    const settle = () => new Promise((r) => setTimeout(r, 20))
    try {
      const script = fs.readFileSync(frameJs, 'utf8').replace('__T__', 'tok')
      new Function('window', 'document', script)(win, win.document)
      await settle()
      got.length = 0

      const ping = (data: unknown, source: unknown) =>
        win.dispatchEvent(new MessageEvent('message', { data, source: source as Window }))
      ping(PING, win)
      ping({ type: 'other' }, win.parent)
      await settle()
      expect(got).toEqual([])
      ping(PING, win.parent)
      await settle()
      expect(got).toEqual([{ type: 'alweice-picture', ready: 'tok' }])
    } finally {
      window.removeEventListener('message', listen)
      iframe.remove()
    }
  })

  describe('a busy main thread', () => {
    // A message can wait while the main thread is busy; its `timeStamp` says when it came in.
    let at = 0
    beforeEach(() => {
      vi.useRealTimers()
      vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
      at = 1000
      vi.spyOn(performance, 'now').mockImplementation(() => at)
    })
    function readyAt(token: string, win: Window, cameIn: number) {
      const e = new MessageEvent('message', { data: { type: 'alweice-picture', ready: token }, source: win })
      Object.defineProperty(e, 'timeStamp', { value: cameIn })
      window.dispatchEvent(e)
    }
    function busyFrame() {
      const f = frame()
      const iframe = f.wrapper.get('iframe').element as HTMLIFrameElement
      const token = new URL(iframe.getAttribute('src')!, 'http://hub.test').searchParams.get('t')!
      return { ...f, readyAt: (cameIn: number) => readyAt(token, iframe.contentWindow!, cameIn) }
    }

    it('a ready that came in time counts when it is handled late', () => {
      const f = busyFrame()
      f.load()
      at = 1000 + READY_WAIT_MS + 1300
      f.readyAt(1000 + 100)
      expect(f.wrapper.emitted('ready')).toHaveLength(1)
      vi.advanceTimersByTime(READY_WAIT_MS * 3)
      expect(f.wrapper.emitted('navigated')).toBeUndefined()
    })

    it('a late timer gives way to a ready queued before it', () => {
      const f = busyFrame()
      f.load()
      at = 1000 + READY_WAIT_MS + 1300
      vi.advanceTimersToNextTimer()
      expect(f.wrapper.emitted('navigated')).toBeUndefined()
      f.readyAt(1000 + 100)
      vi.advanceTimersByTime(READY_WAIT_MS * 3)
      expect(f.wrapper.emitted('ready')).toHaveLength(1)
      expect(f.wrapper.emitted('navigated')).toBeUndefined()
    })

    it('with no ready a late timer still puts the frame away', () => {
      const f = busyFrame()
      f.load()
      at = 1000 + READY_WAIT_MS + 1300
      vi.advanceTimersToNextTimer()
      expect(f.wrapper.emitted('navigated')).toBeUndefined()
      vi.advanceTimersToNextTimer()
      expect(f.wrapper.emitted('navigated')).toHaveLength(1)
    })

    it('a ready that came in after the wait does not count', () => {
      const f = busyFrame()
      f.load()
      at = 1000 + READY_WAIT_MS + 200
      f.readyAt(1000 + READY_WAIT_MS + 100)
      expect(f.wrapper.emitted('ready')).toBeUndefined()
      vi.advanceTimersByTime(READY_WAIT_MS * 3)
      expect(f.wrapper.emitted('navigated')).toHaveLength(1)
    })
  })

  it('a second load is navigating', () => {
    const f = frame()
    f.load()
    f.ready()
    expect(f.wrapper.emitted('navigated')).toBeUndefined()
    f.load()
    expect(f.wrapper.emitted('navigated')).toHaveLength(1)
  })
})

describe("another machine's picture (PRD-33)", () => {
  afterEach(() => {
    wrapper?.unmount()
    wrapper = undefined
  })

  it('the frame loads it through that machine; this one as before (V24)', () => {
    const props = { id: 'p1', title: 'A picture', max: () => 800, enlarged: false, height: 160 }
    const srcOf = (w: VueWrapper) => {
      const src = w.get('iframe').attributes('src')!
      return src.replace(/t=[^&]+$/, 't=<token>')
    }
    wrapper = mount(PictureFrame, {
      props,
      global: { provide: { [machineKey as symbol]: computed(() => 'a') } },
    })
    expect(srcOf(wrapper)).toBe('/api/machines/a/api/pictures/p1/view?t=<token>')
    wrapper.unmount()
    wrapper = mount(PictureFrame, { props })
    expect(srcOf(wrapper)).toBe('/api/pictures/p1/view?t=<token>')
  })
})
