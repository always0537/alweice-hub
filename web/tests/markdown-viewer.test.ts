// A Markdown file in its tab: read whole then laid out, scripts never run, links and anchors, the
// line gone to, the file changing, coming back to the tab, a file that cannot be read; and the
// viewer registered for markdown files.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, type VueWrapper } from '@vue/test-utils'
import MarkdownViewer from '../src/components/files/MarkdownViewer.vue'
import { resetFileTabs } from '../src/files/fileTabs'
import { openFolderLink } from '../src/files/extraPanes'
import { transfersView } from '../src/files/transfersView'
import { viewerFor } from '../src/files/viewers'
import '../src/files/registerViewers'
import { openFile } from '../src/workspace/tabs'
import { contentCalls, contentKey, flush, offsetsAsked, piece, statOf, serveEdit } from './file-tab-helpers'
import {
  answer,
  calls,
  error,
  later,
  open,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { fakeResizes } from './resize-helpers'

vi.mock('../src/workspace/tabs', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/workspace/tabs')>()),
  openFile: vi.fn(),
}))
vi.mock('../src/files/extraPanes', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/files/extraPanes')>()),
  openFolderLink: vi.fn(),
}))

useFakeCore()

const PATH = '/w/docs/a.md'
const mounted: VueWrapper[] = []

function mountViewer(props: { version?: number; line?: number } = {}) {
  const w = mount(MarkdownViewer, {
    props: { machine: 'local', path: PATH, version: 0, ...props },
    attachTo: document.body,
  })
  mounted.push(w)
  return w
}

/** The file holds `text`, read in one piece. */
function serveText(text: string, mtime = 1) {
  answer(contentKey(PATH), piece(text, { mtime }))
}

const scrollerOf = (w: VueWrapper) => w.get('[data-test=markdown-scroll]').element as HTMLElement

/**
 * Lays the page out as a browser would: each element with a source line starts `(line - 1) * 50`
 * px down the content, `tops` places others by their id; the scroller's top is 0, and what is in
 * it moves up as it scrolls.
 */
function layout(tops: Record<string, number> = {}) {
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement,
  ) {
    const scroller = this.closest<HTMLElement>('[data-test=markdown-scroll]')
    let top = 0
    if (this !== scroller) {
      const line = this.dataset.sourceLine
      const y = this.id in tops ? tops[this.id]! : line ? (Number(line) - 1) * 50 : 0
      top = y - (scroller?.scrollTop ?? 0)
    }
    return { top, bottom: top + 100, left: 0, right: 0, width: 0, height: 100, x: 0, y: top } as DOMRect
  })
}

function sized(el: HTMLElement, scrollHeight: number, clientHeight: number) {
  Object.defineProperty(el, 'scrollHeight', { value: scrollHeight, configurable: true })
  Object.defineProperty(el, 'clientHeight', { value: clientHeight, configurable: true })
}

beforeEach(() => {
  resetFileTabs()
  vi.mocked(openFile).mockClear()
  vi.mocked(openFolderLink).mockClear()
})

afterEach(() => {
  for (const w of mounted.splice(0)) w.unmount()
  vi.restoreAllMocks()
})

describe('reading and drawing (V9)', () => {
  it('reads every piece, then draws the file laid out', async () => {
    const text = '# Title\n\n' + 'x'.repeat(20) + '\n'
    const bytes = new TextEncoder().encode(text)
    expect(bytes.length).toBe(30)
    const last = later()
    answer(contentKey(PATH, 0), piece(bytes.slice(0, 10), { size: 30 }))
    answer(contentKey(PATH, 10), piece(bytes.slice(10, 20), { size: 30, later: true }))
    answer(contentKey(PATH, 20), last.reply)
    const w = mountViewer()
    await flush()
    expect(offsetsAsked(PATH)).toEqual([0, 10, 20])
    expect(w.get('[data-test=markdown-loading]').text()).toBe('Loading…')
    expect(w.find('[data-test=markdown-body]').exists()).toBe(false)
    last.give(piece(bytes.slice(20), { size: 30, later: true }))
    await flush()
    expect(w.find('[data-test=markdown-loading]').exists()).toBe(false)
    const body = w.get('[data-test=markdown-body]')
    expect(body.classes()).toContain('md')
    expect(body.get('h1').text()).toBe('Title')
    expect(body.text()).not.toContain('# ')
  })

  it('reads in the encoding the core found', async () => {
    answer(contentKey(PATH), piece([0xa4, 0xa4, 0xa4, 0xe5], { encoding: 'big5' }))
    const w = mountViewer()
    await flush()
    expect(w.get('[data-test=markdown-body]').text()).toBe('中文')
  })
})

describe('scripts (V10)', () => {
  it('never runs a script in the file', async () => {
    serveText('<script>window.__pwned = 1</script><img src="x.png" onerror="window.__pwned = 2">')
    const w = mountViewer()
    await flush()
    const body = w.get('[data-test=markdown-body]')
    expect(body.find('script').exists()).toBe(false)
    expect(body.get('img').attributes('onerror')).toBeUndefined()
    expect((window as unknown as { __pwned?: number }).__pwned).toBeUndefined()
  })
})

/** Clicks link `n` of the body; whether something before the document stopped the browser. */
function click(w: VueWrapper, n = 0): boolean {
  const a = w.findAll('[data-test=markdown-body] a')[n]!.element
  let prevented = false
  const after = (e: Event) => {
    prevented = e.defaultPrevented
    // jsdom cannot follow it.
    e.preventDefault()
  }
  document.addEventListener('click', after)
  a.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }))
  document.removeEventListener('click', after)
  return prevented
}

describe('links (V11)', () => {
  it('opens a file linked to as its tab', async () => {
    serveText('[b](./b.md)')
    answer('POST /api/files/stat', statOf('/w/docs/b.md', 1, 1))
    const w = mountViewer()
    await flush()
    expect(click(w)).toBe(true)
    await flush()
    const stat = calls.find((c) => c.path === '/api/files/stat')!
    expect(JSON.parse(stat.body!)).toEqual({ paths: ['/w/docs/b.md'] })
    expect(openFile).toHaveBeenCalledWith('local', '/w/docs/b.md')
    expect(openFolderLink).not.toHaveBeenCalled()
  })

  it('shows a folder linked to in the files panel', async () => {
    serveText('[d](./d/)')
    answer('POST /api/files/stat', statOf('/w/docs/d', 0, 0, 'dir'))
    const w = mountViewer()
    await flush()
    // The transfers list open over the tree closes: the folder shows.
    transfersView.open = true
    expect(click(w)).toBe(true)
    await flush()
    expect(openFolderLink).toHaveBeenCalledWith('local', '/w/docs/d')
    expect(transfersView.open).toBe(false)
    expect(openFile).not.toHaveBeenCalled()
  })

  it('opens a path that is not there, or cannot be looked at, all the same', async () => {
    serveText('[b](./b.md)')
    answer('POST /api/files/stat', statOf('/w/docs/b.md', 0, 0, 'missing'), error(400, 'BAD_REQUEST', 'x'))
    const w = mountViewer()
    await flush()
    click(w)
    await flush()
    expect(openFile).toHaveBeenLastCalledWith('local', '/w/docs/b.md')
    click(w)
    await flush()
    expect(openFile).toHaveBeenCalledTimes(2)
    expect(openFile).toHaveBeenLastCalledWith('local', '/w/docs/b.md')
  })

  it('leaves links to the web to the browser', async () => {
    serveText('[e](https://e.com)')
    const w = mountViewer()
    await flush()
    expect(click(w)).toBe(false)
    await flush()
    expect(openFile).not.toHaveBeenCalled()
    expect(openFolderLink).not.toHaveBeenCalled()
    expect(calls.some((c) => c.path === '/api/files/stat')).toBe(false)
  })
})

describe('anchors (V12)', () => {
  it('scrolls to the heading in the same tab', async () => {
    serveText('[安裝](#安裝)\n\n# 安裝\n\n[x](#nope)\n\n[s](#Setup)\n\n## setup')
    const w = mountViewer()
    await flush()
    layout({ 'user-content-安裝': 500, 'user-content-setup': 800 })
    const scroller = scrollerOf(w)
    expect(click(w, 0)).toBe(true)
    expect(scroller.scrollTop).toBe(500)
    expect(click(w, 1)).toBe(true)
    expect(scroller.scrollTop).toBe(500)
    scroller.scrollTop = 0
    click(w, 2)
    expect(scroller.scrollTop).toBe(800)
  })
})

describe('the line gone to (V13)', () => {
  const text = 'a\n\nb\n\nc\n\nd\n\n\ne\nf\ng\nh\n'

  it('marks the element holding the line and scrolls to it', async () => {
    serveText(text)
    layout()
    const w = mountViewer({ line: 12 })
    await flush()
    const target = w.get('[data-line-target]')
    expect(target.attributes('data-source-line')).toBe('10')
    expect(target.classes()).toContain('bg-accent-tint')
    expect(scrollerOf(w).scrollTop).toBe(9 * 50 - 60)

    await w.setProps({ line: 3 })
    const moved = w.findAll('[data-line-target]')
    expect(moved).toHaveLength(1)
    expect(moved[0]!.attributes('data-source-line')).toBe('3')
    expect(moved[0]!.classes()).toContain('bg-accent-tint')
    expect(w.findAll('.bg-accent-tint')).toHaveLength(1)
    expect(scrollerOf(w).scrollTop).toBe(2 * 50 - 60)
  })

  it('goes to the end without a mark past the last line', async () => {
    serveText(text)
    layout()
    const w = mountViewer({ line: 99 })
    await flush()
    sized(scrollerOf(w), 1000, 200)
    await w.setProps({ line: 100 })
    expect(w.find('[data-line-target]').exists()).toBe(false)
    expect(scrollerOf(w).scrollTop).toBe(800)
  })
})

describe('the file changing (V14)', () => {
  it('reads it again whole and only then shows the new content', async () => {
    serveText('# Old')
    const w = mountViewer()
    await flush()
    const again = later()
    answer(contentKey(PATH), again.reply)
    await w.setProps({ version: 1 })
    await flush()
    expect(contentCalls(PATH)).toHaveLength(2)
    expect(w.get('h1').text()).toBe('Old')
    again.give(piece('# New', { mtime: 2 }))
    await flush()
    expect(w.get('h1').text()).toBe('New')
  })

  it('reads once more after a change while reading, never two at once', async () => {
    serveText('# v0')
    const w = mountViewer()
    await flush()
    const first = later()
    const second = later()
    answer(contentKey(PATH), first.reply, second.reply)
    await w.setProps({ version: 1 })
    await flush()
    await w.setProps({ version: 2 })
    await flush()
    expect(contentCalls(PATH)).toHaveLength(2)
    first.give(piece('# v1'))
    await flush()
    expect(contentCalls(PATH)).toHaveLength(3)
    second.give(piece('# v2'))
    await flush()
    expect(w.get('h1').text()).toBe('v2')
  })

  it('keeps what is shown when reading again fails', async () => {
    serveText('# Old')
    const w = mountViewer()
    await flush()
    answer(contentKey(PATH), error(400, 'BAD_REQUEST', 'x'))
    await w.setProps({ version: 1 })
    await flush()
    expect(w.get('h1').text()).toBe('Old')
    expect(w.find('[data-test=viewer-error]').exists()).toBe(false)
  })

  it('stays where it is when every change is below the view', async () => {
    const paras = (last: string) =>
      Array.from({ length: 10 }, (_, i) => (i === 9 ? last : `p${i + 1}`)).join('\n\n')
    serveText(paras('end'))
    const w = mountViewer()
    await flush()
    layout()
    const scroller = scrollerOf(w)
    sized(scroller, 2000, 200)
    scroller.scrollTop = 150
    serveText(paras('changed'), 2)
    await w.setProps({ version: 1 })
    await flush()
    expect(w.text()).toContain('changed')
    expect(scroller.scrollTop).toBe(150)
  })
})

describe('coming back to the tab (V15)', () => {
  it('shows what was read and where it was, without reading again', async () => {
    serveText(Array.from({ length: 20 }, (_, i) => `p${i + 1}`).join('\n\n'))
    layout()
    const w = mountViewer()
    await flush()
    const scroller = scrollerOf(w)
    scroller.scrollTop = 400
    await w.get('[data-test=markdown-scroll]').trigger('scroll')
    w.unmount()
    mounted.splice(mounted.indexOf(w), 1)
    const asked = contentCalls(PATH).length

    const back = mountViewer()
    expect(back.find('[data-test=markdown-loading]').exists()).toBe(false)
    expect(back.get('[data-test=markdown-body]').text()).toContain('p20')
    await flush()
    expect(contentCalls(PATH)).toHaveLength(asked)
    expect(scrollerOf(back).scrollTop).toBe(400)
  })
})

describe('a file that cannot be read (V16)', () => {
  const cut = () =>
    new ReadableStream<Uint8Array>({
      start(c) {
        c.enqueue(new Uint8Array([0x61]))
        c.error(new Error('cut'))
      },
    })

  it('says so and reads again from the start on Retry', async () => {
    for (const failure of [
      error(400, 'BAD_REQUEST', 'x'),
      { status: 200, headers: { 'X-File-Size': '5', 'X-File-Mtime': '1' }, raw: cut() },
    ]) {
      resetFileTabs()
      calls.length = 0
      answer(contentKey(PATH), failure, piece('# Hi'))
      const w = mountViewer()
      await flush()
      expect(w.get('[data-test=viewer-error]').text()).toBe('Cannot read this file.')
      await w.get('[data-test=viewer-retry]').trigger('click')
      await flush()
      expect(offsetsAsked(PATH)).toEqual([0, 0])
      expect(w.find('[data-test=viewer-error]').exists()).toBe(false)
      expect(w.get('h1').text()).toBe('Hi')
      w.unmount()
      mounted.splice(mounted.indexOf(w), 1)
    }
  })

  it('leaves a file gone to the tab', async () => {
    answer(contentKey(PATH), error(404, 'FILE_NOT_FOUND', 'That file does not exist.'))
    const w = mountViewer()
    await flush()
    expect(w.find('[data-test=viewer-error]').exists()).toBe(false)
    expect(document.body.textContent).not.toContain("Can't reach")
  })
})

describe('registered (V17)', () => {
  it('is the viewer of markdown files', () => {
    expect(viewerFor('markdown')).toBe(MarkdownViewer)
  })

  it('shows a markdown file opened as a tab', async () => {
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', { status: 200, body: { sessions: [sessionOf('S1')], seq: 0, run: 'R' } })
    answer('GET /api/sessions/S1/items', 'pending')
    answer('POST /api/files/link/resolve', { status: 200, body: { machine: 'local', path: PATH } })
    answer('POST /api/files/watch', { status: 200, body: { lease: 'L1', watching: [PATH], fallback: [] } })
    answer('POST /api/files/stat', statOf(PATH, 5, 1))
    serveText('# Hi\n')
    serveEdit(PATH, '# Hi\n')
    await open('/files/c1')
    await settle()
    expect(wrapper.find('[data-test=markdown-viewer]').exists()).toBe(true)
    expect(wrapper.find('[data-test=text-viewer]').exists()).toBe(false)
    expect(wrapper.get('[data-test=markdown-body] h1').text()).toBe('Hi')
    expect(wrapper.find('[data-test=mode-view]').exists()).toBe(true)
  })
})

describe('its width changing (PRD-42 V21)', () => {
  it('keeps what is at the top where it was', async () => {
    const { resized, frame } = fakeResizes()
    let width = 800
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockImplementation(() => width)
    // Each line of the file is as high as the text gets narrow.
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      const scroller = this.closest<HTMLElement>('[data-test=markdown-scroll]')
      const high = 40000 / width
      const line = Number(this.dataset.sourceLine ?? 1)
      const top = this === scroller ? 0 : (line - 1) * high - (scroller?.scrollTop ?? 0)
      return new DOMRect(0, top, width, high)
    })
    serveText(Array.from({ length: 20 }, (_, i) => `para ${i}`).join('\n\n'))
    const w = mountViewer()
    await flush()
    resized()
    const scroller = scrollerOf(w)
    const scrollTo = (y: number) => {
      scroller.scrollTop = y
      scroller.dispatchEvent(new Event('scroll'))
      frame()
    }
    // The paragraph of line 5 starts at 200.
    scrollTo(210)
    for (width of [400, 200, 800]) {
      // As the browser may, before the change of width is told.
      scrollTo(scroller.scrollTop + 300)
      resized()
      expect(scroller.scrollTop).toBe((4 * 40000) / width + 10)
      scrollTo(scroller.scrollTop)
    }
  })

  it('keeps the line gone to, not where it was before', async () => {
    const { resized } = fakeResizes()
    let width = 800
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockImplementation(() => width)
    layout()
    serveText(Array.from({ length: 40 }, (_, i) => `para ${i}`).join('\n\n'))
    const first = mountViewer()
    await flush()
    scrollerOf(first).scrollTop = 1610
    first.unmount()
    // No scroll event comes: a new one is at the top already.
    const w = mountViewer({ line: 1 })
    await flush()
    expect(scrollerOf(w).scrollTop).toBe(0)
    width = 600
    resized()
    expect(scrollerOf(w).scrollTop).toBe(0)
  })
})
