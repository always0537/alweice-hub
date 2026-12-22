// The View and Edit modes of a Markdown or html file (PRD-40): the buttons, the mode each tab
// remembers and what View shows, put into the frame around a file being edited as its tab does.
import { mount, type VueWrapper } from '@vue/test-utils'
import { EditorView } from '@codemirror/view'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { defineComponent, effectScope, type EffectScope, h, nextTick } from 'vue'
import { createMemoryHistory } from 'vue-router'
import EditFrame from '../src/components/files/EditFrame.vue'
import HtmlViewer, { RENEW_MS } from '../src/components/files/HtmlViewer.vue'
import ModeSwitch from '../src/components/files/ModeSwitch.vue'
import RenderedView from '../src/components/files/RenderedView.vue'
import { FETCH_BYTES } from '../src/files/api'
import { type EditDoc, openEdit } from '../src/files/edit/edits'
import { fileTabEntry, resetFileTabs } from '../src/files/fileTabs'
import { resetTextPrefs } from '../src/files/textPrefs'
import { viewerKindOf } from '../src/files/viewers'
import { machinesState } from '../src/machines'
import { makeRouter } from '../src/router'
import { session } from '../src/session'
import { fileModeOf, startTabs, tabs, TABS_KEY } from '../src/workspace/tabs'
import { arrive, fakeAbove, fakeFile } from './edit-helpers'
import { box, filesChanged, openEvents } from './file-tab-helpers'
import { answer, calls, error, FakeXhr, later, useFakeCore } from './harness'

useFakeCore()

const MD = '/w/docs/a.md'
const HTML = '/w/docs/a.html'
const T1 = 'a'.repeat(32)
const T2 = 'b'.repeat(32)
const urlOf = (token: string) => `/files-view/${token}/w/docs/a.html`
const issued = (token: string) => ({
  status: 200,
  body: { token, url: urlOf(token), expiresIn: 120 },
})
const TOKEN = 'POST /api/files/view-token'
const RENEW = 'POST /api/files/view-token/renew'
const textKey = (token: string) => `PUT /api/files/view-text?token=${token}`
const DONE = { status: 204 }
const GONE = error(404, 'VIEW_TOKEN_GONE', 'This preview has expired.')
let mounted: VueWrapper[] = []
let scope: EffectScope

beforeEach(() => {
  vi.useFakeTimers()
  session.phase = 'ready'
  session.signedIn = true
  resetFileTabs()
  resetTextPrefs()
  scope = effectScope(true)
  answer(TOKEN, issued(T1), issued(T2))
  answer(RENEW, DONE)
  for (const token of [T1, T2]) answer(textKey(token), DONE)
})
afterEach(() => {
  for (const w of mounted.splice(0)) w.unmount()
  scope.stop()
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.restoreAllMocks()
})

const Tab = defineComponent({
  props: {
    machine: { type: String, required: true },
    path: { type: String, required: true },
    line: { type: Number, default: undefined },
  },
  setup: (p) => () => {
    const viewed = viewerKindOf(p.path, 'text') !== 'text' && fileModeOf(p.machine, p.path) === 'view'
    type Given = { doc: EditDoc }
    return h(EditFrame, { ...p }, {
      mode: ({ doc }: Given) => h(ModeSwitch, { ...p, doc }),
      ...(viewed ? { default: ({ doc }: Given) => h(RenderedView, { ...p, doc }) } : {}),
    })
  },
})

/** Shows file `path` in the only tab there is. */
async function open(path = MD, m = 'local') {
  sessionStorage.setItem(
    TABS_KEY,
    JSON.stringify({ tabs: [{ kind: 'file', machine: m, path }], active: null }),
  )
  scope.run(() => startTabs(makeRouter(createMemoryHistory())))
  const w = mount(Tab, { props: { machine: m, path }, attachTo: document.body })
  mounted.push(w)
  await arrive()
  return { w, doc: openEdit(m, path) }
}
type Shown = Awaited<ReturnType<typeof open>>['w']

const has = (w: Shown, name: string) => w.find(`[data-test=${name}]`).exists()
async function press(w: Shown, mode: 'view' | 'edit') {
  await w.get(`[data-test=mode-${mode}]`).trigger('click')
  await arrive()
}
const viewOf = (w: Shown) =>
  EditorView.findFromDOM(
    w.get('[data-test=text-editor]').element.shadowRoot!.querySelector<HTMLElement>('.cm-content')!,
  )!
async function type(w: Shown, insert: string) {
  viewOf(w).dispatch({ changes: { from: 0, insert }, userEvent: 'input.type' })
  await nextTick()
}

const bodyOf = (w: Shown) => w.get('[data-test=markdown-body]')
const scrollerOf = (w: Shown) => w.get('[data-test=markdown-scroll]').element as HTMLElement
const contentReads = () => calls.filter((c) => c.path.includes('/api/files/content'))
/** What was asked about previews, as `METHOD path`, and the texts given, oldest first. */
const previews = () =>
  calls.filter((c) => c.path.includes('/api/files/view-')).map((c) => `${c.method} ${c.path}`)
const textsSent = () =>
  calls.filter((c) => c.path.startsWith('/api/files/view-text')).map((c) => c.body)
const paragraphs = (n: number, last = `p${n}`) =>
  Array.from({ length: n }, (_, i) => (i === n - 1 ? last : `p${i + 1}`)).join('\n\n')

/** Each element of the page laid out starts `(line - 1) * 50` px down, as far as line `end`. */
function layout(end: number) {
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement,
  ) {
    const scroller = this.closest<HTMLElement>('[data-test=markdown-scroll]')
    const line = Number(this.dataset.sourceLine ?? 1)
    const top = scroller && this !== scroller ? (line - 1) * 50 - scroller.scrollTop : 0
    return new DOMRect(0, top, 100, 100)
  })
  vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(end * 50)
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(200)
}

describe('the buttons', () => {
  it.each(['a.md', 'a.markdown', 'a.html', 'a.HTM'])('are there for %s, one pressed (V3)', async (name) => {
    fakeFile(`/w/${name}`, 'one')
    const { w } = await open(`/w/${name}`)
    const buttons = () =>
      w.findAll('[data-test^=mode-]').map((b) => [b.text(), b.attributes('aria-pressed')])
    expect(buttons()).toEqual([
      ['View', 'true'],
      ['Edit', 'false'],
    ])
    expect(has(w, 'text-editor')).toBe(false)
    await press(w, 'edit')
    expect(buttons()).toEqual([
      ['View', 'false'],
      ['Edit', 'true'],
    ])
    expect(has(w, 'text-editor')).toBe(true)
  })

  it.each(['', 'one'])('are not there for other text: %j (V3)', async (text) => {
    fakeFile('/w/a.txt', text)
    const { w } = await open('/w/a.txt')
    expect(w.findAll('[data-test^=mode-]')).toHaveLength(0)
    expect(tabs.value).toEqual([{ kind: 'file', machine: 'local', path: '/w/a.txt' }])
  })
})

describe('a file opened empty', () => {
  it('is edited, also once something is typed, until View is picked (V4)', async () => {
    fakeFile(MD, '')
    const { w } = await open()
    const edited = [{ kind: 'file', machine: 'local', path: MD, mode: 'edit' }]
    expect(tabs.value).toEqual(edited)
    expect(has(w, 'text-editor')).toBe(true)
    await type(w, 'a')
    await arrive()
    expect(tabs.value).toEqual(edited)
    expect(has(w, 'text-editor')).toBe(true)

    await type(w, 'b')
    await press(w, 'view')
    expect(bodyOf(w).text()).toBe('ba')
    // Its tab gone back to: what the user picked stays.
    mounted.splice(0)[0]!.unmount()
    const back = mount(Tab, { props: { machine: 'local', path: MD } })
    mounted.push(back)
    await arrive()
    expect(bodyOf(back).text()).toBe('ba')
  })

  it('asks for no preview, also when it was read before it is shown (V4)', async () => {
    fakeFile(HTML, '')
    openEdit('local', HTML)
    await arrive()
    const { w } = await open(HTML)
    expect(has(w, 'text-editor')).toBe(true)
    expect(previews()).toHaveLength(0)
  })

  it('is not one that others emptied (V4)', async () => {
    const file = fakeFile(MD, '# One')
    const { w, doc } = await open()
    file.set('')
    await doc.reopenWith('utf-8')
    await arrive()
    expect(doc.text()).toBe('')
    expect(bodyOf(w).text()).toBe('')
    expect(fileModeOf('local', MD)).toBe('view')
  })
})

describe('a Markdown file viewed', () => {
  it('has what was just typed, without asking the core (V5)', async () => {
    const file = fakeFile(MD, 'one')
    const { w } = await open()
    expect(bodyOf(w).text()).toBe('one')
    await press(w, 'edit')
    await type(w, '# Title\n\n')
    const release = file.holdSaves()
    await press(w, 'view')
    expect(bodyOf(w).get('h1').text()).toBe('Title')
    expect(file.text).toBe('one')
    release()
    await arrive()
    expect(bodyOf(w).get('h1').text()).toBe('Title')
    expect(contentReads()).toHaveLength(0)
  })

  it('is read in the encoding picked (V6)', async () => {
    fakeFile(MD, '中文', { encoding: 'gbk' })
    const { w, doc } = await open()
    expect(bodyOf(w).text()).toBe('中文')
    await press(w, 'edit')
    await doc.reopenWith('big5')
    await press(w, 'view')
    expect(bodyOf(w).text()).toBe('\ufffd\ufffd')
    await doc.reopenWith('gbk')
    await arrive()
    expect(bodyOf(w).text()).toBe('中文')
    expect(contentReads()).toHaveLength(0)
  })

  it('follows the file others change, in place (V7)', async () => {
    const file = fakeFile(MD, paragraphs(10))
    openEvents()
    const { w } = await open()
    layout(20)
    const scroller = scrollerOf(w)
    const change = async (text: string) => {
      file.set(text)
      filesChanged(MD)
      await vi.advanceTimersByTimeAsync(1000)
      await arrive()
    }
    scroller.scrollTop = 420
    await change(paragraphs(10, 'changed'))
    expect(bodyOf(w).text()).toContain('changed')
    expect(scroller.scrollTop).toBe(420)
    await change(`first\n\n${paragraphs(10)}`)
    expect(bodyOf(w).text()).toContain('first')
    expect(scroller.scrollTop).toBe(420)
    await change('short')
    expect(bodyOf(w).text()).toBe('short')
    expect(scroller.scrollTop).toBe(20 * 50 - 200)
    expect(contentReads()).toHaveLength(0)
  })

  it('and the editor each keep where they were (V8)', async () => {
    fakeFile(MD, paragraphs(40))
    const { w } = await open()
    layout(80)
    scrollerOf(w).scrollTop = 420
    await press(w, 'edit')
    viewOf(w).scrollDOM.scrollTop = 200
    await press(w, 'view')
    const left = { ...fileTabEntry('local', MD).scroll! }
    expect(left.line).toBeGreaterThan(0)
    expect(scrollerOf(w).scrollTop).toBe(420)
    scrollerOf(w).scrollTop = 1010
    const scroll = vi.spyOn(EditorView, 'scrollIntoView')
    await press(w, 'edit')
    expect(scroll).toHaveBeenLastCalledWith(
      viewOf(w).state.doc.line(left.line + 1).from,
      expect.objectContaining({ y: 'start', yMargin: -left.offset }),
    )
    await press(w, 'view')
    expect(scrollerOf(w).scrollTop).toBe(1010)
  })

  it('goes to the line asked for once, whatever the editor went to (V8)', async () => {
    fakeFile(MD, paragraphs(40))
    layout(80)
    const { w } = await open()
    await w.setProps({ line: 21 })
    expect(scrollerOf(w).scrollTop).toBe(20 * 50 - 60)
    scrollerOf(w).scrollTop = 100
    await press(w, 'edit')
    await press(w, 'view')
    expect(scrollerOf(w).scrollTop).toBe(100)
    expect(bodyOf(w).get('[data-line-target]').attributes('data-source-line')).toBe('21')
  })

  it('stays on the screen when what is above it gets higher or lower (V9)', async () => {
    const setHeight = fakeAbove()
    fakeFile(MD, paragraphs(40))
    const { w } = await open()
    const scroller = scrollerOf(w)
    scroller.scrollTop = 500
    setHeight(72)
    expect(scroller.scrollTop).toBe(540)
    setHeight(32)
    expect(scroller.scrollTop).toBe(500)
  })

  it('never runs a script in it (V19)', async () => {
    fakeFile(MD, '<script>window.__pwned = 1</script><img src="x.png" onerror="window.__pwned = 2">')
    const { w } = await open()
    expect(bodyOf(w).find('script').exists()).toBe(false)
    expect(bodyOf(w).get('img').attributes('onerror')).toBeUndefined()
    expect((window as unknown as { __pwned?: number }).__pwned).toBeUndefined()
  })
})

const VIEWERS = [
  ['a.md', 'markdown-viewer'],
  ['a.html', 'html-viewer'],
]

describe.each(VIEWERS)('%s without a text to edit', (name, viewer) => {
  const path = `/w/docs/${name}`
  const nothingAsked = () => {
    expect(contentReads()).toHaveLength(0)
    expect(previews()).toHaveLength(0)
  }

  it('is loading until it is read (V21)', async () => {
    const file = fakeFile(path, 'one')
    const release = file.holdReads()
    const { w } = await open(path)
    expect(w.get('[data-test=edit-loading]').text()).toBe('Loading…')
    expect(has(w, viewer)).toBe(false)
    nothingAsked()
    release()
    await arrive()
    expect(has(w, viewer)).toBe(true)
  })

  it.each([
    ['cannot be read', 'one', 'IO'],
    ['is no text', '\0one', null],
  ])('says that it %s (V21)', async (_, text, code) => {
    const file = fakeFile(path, text)
    file.failReads(code)
    const { w } = await open(path)
    expect(w.get('[data-test=edit-error]').text()).toBe('Cannot read this file.')
    expect(has(w, viewer)).toBe(false)
    nothingAsked()
    file.failReads(null)
    file.text = 'two'
    await w.get('[data-test=edit-retry]').trigger('click')
    await arrive()
    expect(has(w, viewer)).toBe(true)
  })
})

describe('an html file viewed', () => {
  const frame = (w: Shown) => w.get('[data-test=html-frame]')
  const step = async (ms: number) => {
    await vi.advanceTimersByTimeAsync(ms)
    await arrive()
  }
  const failed = (w: Shown) => {
    expect(w.get('[data-test=viewer-error]').text()).toBe('Cannot read this file.')
    expect(w.get('[data-test=viewer-retry]').text()).toBe('Retry')
    expect(has(w, 'html-frame')).toBe(false)
    expect(session.phase).toBe('ready')
  }
  const retry = async (w: Shown) => {
    await w.get('[data-test=viewer-retry]').trigger('click')
    await arrive()
  }

  it('loads once the core has the text (V11)', async () => {
    const put = later()
    answer(textKey(T1), put.reply)
    fakeFile(HTML, '<p>中</p>')
    const { w } = await open(HTML)
    expect(previews()).toEqual([TOKEN, textKey(T1)])
    expect(calls.at(-1)).toMatchObject({
      headers: { 'Content-Type': 'application/octet-stream', 'X-Alweice-Upload': '1' },
      body: '<p>中</p>',
    })
    expect(has(w, 'html-frame')).toBe(false)
    expect(w.get('[data-test=html-loading]').text()).toBe('Loading…')
    put.give(DONE)
    await arrive()
    expect(frame(w).attributes('src')).toBe(urlOf(T1))
    expect(contentReads()).toHaveLength(0)
  })

  it('loads again from the same address with the text there is now (V12)', async () => {
    fakeFile(HTML, 'one')
    const { w, doc } = await open(HTML)
    const el = frame(w).element
    const put = later()
    answer(textKey(T1), put.reply, DONE)
    await doc.reopenWith('big5')
    await arrive()
    expect(previews()).toEqual([TOKEN, textKey(T1), textKey(T1)])
    expect(frame(w).element).toBe(el)
    // Changed again before the core answered: only the newest goes, after it.
    await doc.reopenWith('gbk')
    await doc.reopenWith('big5')
    await arrive()
    expect(textsSent()).toHaveLength(2)
    put.give(DONE)
    await arrive()
    expect(textsSent()).toHaveLength(3)
    expect(frame(w).element).not.toBe(el)
    expect(frame(w).attributes()).toMatchObject({ src: urlOf(T1), 'data-load': '2' })
  })

  it('has what was just typed in Edit (V12)', async () => {
    fakeFile(HTML, 'one')
    const { w } = await open(HTML)
    await press(w, 'edit')
    await type(w, 'two ')
    await press(w, 'view')
    expect(textsSent()).toEqual(['one', 'two one'])
    expect(frame(w).attributes('src')).toBe(urlOf(T2))
  })

  it('a token gone is replaced once, and given the text too (V13)', async () => {
    answer(textKey(T1), GONE)
    fakeFile(HTML, 'one')
    const { w } = await open(HTML)
    expect(previews()).toEqual([TOKEN, textKey(T1), TOKEN, textKey(T2)])
    expect(frame(w).attributes('src')).toBe(urlOf(T2))
    mounted.splice(0)[0]!.unmount()

    calls.length = 0
    answer(TOKEN, issued(T1))
    const { w: again } = await open(HTML)
    expect(previews()).toEqual([TOKEN, textKey(T1), TOKEN, textKey(T1)])
    failed(again)
  })

  it('a renewal that needs a new token gives it the text before it loads (V13)', async () => {
    fakeFile(HTML, 'one')
    const { w } = await open(HTML)
    const el = frame(w).element
    const put = later()
    answer(RENEW, GONE, DONE)
    answer(textKey(T2), put.reply)
    await step(RENEW_MS)
    expect(previews().slice(2)).toEqual([RENEW, TOKEN, textKey(T2)])
    expect(frame(w).element).toBe(el)
    put.give(DONE)
    await arrive()
    expect(frame(w).attributes()).toMatchObject({ src: urlOf(T2), 'data-load': '2' })
  })

  it.each([
    ['the text does not fit', textKey(T1), error(507, 'DISK_FULL', 'm')],
    ['the Hub does not take the text', textKey(T1), 'network-error' as const],
    ['the Hub gives no token', TOKEN, 'network-error' as const],
  ])('%s: says so, and starts over when asked (V14)', async (_, key, why) => {
    answer(key, why)
    fakeFile(HTML, 'one')
    const { w } = await open(HTML)
    failed(w)
    calls.length = 0
    answer(TOKEN, issued(T1))
    answer(textKey(T1), DONE)
    await retry(w)
    expect(previews()).toEqual([TOKEN, textKey(T1)])
    expect(frame(w).attributes('src')).toBe(urlOf(T1))
  })

  it('a changed text the core does not take: the old page goes (V14)', async () => {
    fakeFile(HTML, 'one')
    const { w, doc } = await open(HTML)
    answer(textKey(T1), error(507, 'DISK_FULL', 'm'))
    await doc.reopenWith('big5')
    await arrive()
    failed(w)
    await retry(w)
    expect(frame(w).attributes('src')).toBe(urlOf(T2))
    await step(RENEW_MS)
    expect(previews().filter((x) => x === RENEW)).toHaveLength(1)
  })

  it('a renewal without an answer keeps the page, and the next one tries again (V14)', async () => {
    fakeFile(HTML, 'one')
    const { w } = await open(HTML)
    const el = frame(w).element
    answer(RENEW, 'network-error', DONE)
    await step(RENEW_MS)
    expect(frame(w).element).toBe(el)
    expect(session.phase).toBe('ready')
    await step(RENEW_MS)
    expect(previews().slice(2)).toEqual([RENEW, RENEW])
    expect(frame(w).element).toBe(el)
  })

  it('a text changed during a renewal that fails is still shown (V14)', async () => {
    fakeFile(HTML, 'one')
    const { w, doc } = await open(HTML)
    const renewal = later()
    answer(RENEW, renewal.reply)
    answer(textKey(T1), GONE)
    answer(textKey(T2), 'network-error', DONE)
    await step(RENEW_MS)
    await doc.reopenWith('big5')
    renewal.give(GONE)
    await arrive()
    expect(frame(w).attributes()).toMatchObject({ src: urlOf(T2), 'data-load': '2' })
  })

  it('a large text goes the way a large save does (V15)', async () => {
    fakeFile(HTML, 'x'.repeat(FETCH_BYTES))
    const { w } = await open(HTML)
    expect(textsSent()).toHaveLength(1)
    await press(w, 'edit')
    vi.stubGlobal('XMLHttpRequest', FakeXhr)
    // Three bytes.
    await type(w, '中')
    await press(w, 'view')
    expect(textsSent()).toHaveLength(1)
    const xhr = FakeXhr.all.find((x) => x.url.startsWith('/api/files/view-text'))!
    expect(xhr).toMatchObject({
      method: 'PUT',
      url: `/api/files/view-text?token=${T2}`,
      headers: { 'Content-Type': 'application/octet-stream', 'X-Alweice-Upload': '1' },
      body: `中${'x'.repeat(FETCH_BYTES)}`,
    })
    expect(has(w, 'html-frame')).toBe(false)
    xhr.respond(204)
    await arrive()
    expect(frame(w).attributes('src')).toBe(urlOf(T2))
  })

  it('of another machine is still given to this one (V16)', async () => {
    machinesState.list = [box({ features: ['files', 'files-edit'] })]
    machinesState.order = ['local', 'm1']
    machinesState.loaded = true
    fakeFile(HTML, 'one', {}, 'm1')
    const { w } = await open(HTML, 'm1')
    expect(previews()).toEqual([TOKEN, textKey(T1)])
    expect(JSON.parse(calls.find((c) => c.path === '/api/files/view-token')!.body!)).toEqual({
      machine: 'm1',
      path: HTML,
    })
    expect(frame(w).attributes('src')).toBe(urlOf(T1))
  })

  it('without editing, a Hub that does not answer is still told by the app (V17)', async () => {
    answer(TOKEN, 'network-error')
    const w = mount(HtmlViewer, { props: { machine: 'local', path: HTML, version: 0 } })
    mounted.push(w)
    await arrive()
    expect(session.phase).toBe('unreachable')
    expect(previews()).toEqual([TOKEN])
  })

  it('one too big: the viewer loads it from the disk (V18)', async () => {
    fakeFile(HTML, 'one').failReads('TOO_BIG')
    const { w } = await open(HTML)
    expect(frame(w).attributes('src')).toBe(urlOf(T1))
    expect(previews()).toEqual([TOKEN])
    await press(w, 'edit')
    expect(w.get('[data-test=edit-note]').text()).toBe('This file is too big to edit here.')
    expect(has(w, 'text-viewer')).toBe(true)
  })

  it('one on an older Hub: the viewer loads it from the disk (V18)', async () => {
    machinesState.list = [box({ features: ['files'] })]
    machinesState.order = ['local', 'm1']
    machinesState.loaded = true
    fakeFile(HTML, 'one', {}, 'm1')
    const { w } = await open(HTML, 'm1')
    expect(frame(w).attributes('src')).toBe(urlOf(T1))
    expect(previews()).toEqual([TOKEN])
    await press(w, 'edit')
    expect(w.get('[data-test=edit-note]').text()).toContain('Update it in Machines')
    expect(has(w, 'text-viewer')).toBe(true)
  })

  it('runs in the same sandbox as without editing (V19)', async () => {
    fakeFile(HTML, 'one')
    const { w } = await open(HTML)
    expect(frame(w).attributes('sandbox')).toBe(
      'allow-scripts allow-popups allow-popups-to-escape-sandbox',
    )
  })
})

describe('a Markdown file the viewer reads by itself', () => {
  it('one too big: whole, and apart from the text shown in Edit (V18)', async () => {
    // More than one piece, which is all the text viewer reads at first.
    const text = `# Top\n\n<!-- ${'x'.repeat(1024 * 1024)} -->\n\nend`
    fakeFile(MD, text).failReads('TOO_BIG')
    const { w } = await open()
    await press(w, 'edit')
    expect(w.get('[data-test=edit-note]').text()).toBe('This file is too big to edit here.')
    expect(has(w, 'text-viewer')).toBe(true)
    await press(w, 'view')
    expect(bodyOf(w).get('h1').text()).toBe('Top')
    expect(bodyOf(w).text()).toContain('end')
  })

  it('one on an older Hub, until it is updated (V18)', async () => {
    const machine = (features: string[]) => {
      machinesState.list = [box({ features })]
      machinesState.order = ['local', 'm1']
      machinesState.loaded = true
    }
    machine(['files'])
    fakeFile(MD, '# Top', {}, 'm1')
    const { w } = await open(MD, 'm1')
    expect(bodyOf(w).get('h1').text()).toBe('Top')
    await press(w, 'edit')
    expect(w.get('[data-test=edit-note]').text()).toContain('Update it in Machines')
    expect(has(w, 'text-viewer')).toBe(true)
    await press(w, 'view')
    const before = contentReads().length
    machine(['files', 'files-edit'])
    await arrive()
    expect(bodyOf(w).get('h1').text()).toBe('Top')
    expect(has(w, 'edit-status')).toBe(true)
    expect(contentReads()).toHaveLength(before)
  })
})
