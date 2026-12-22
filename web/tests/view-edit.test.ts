// The View and Edit modes of a Markdown or html file (PRD-40): the buttons and the mode each tab
// remembers, put into the frame around a file being edited as its tab does.
import { mount, type VueWrapper } from '@vue/test-utils'
import { EditorView } from '@codemirror/view'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { defineComponent, effectScope, type EffectScope, h, nextTick } from 'vue'
import { createMemoryHistory } from 'vue-router'
import EditFrame from '../src/components/files/EditFrame.vue'
import ModeSwitch from '../src/components/files/ModeSwitch.vue'
import { type EditDoc, openEdit } from '../src/files/edit/edits'
import { resetFileTabs } from '../src/files/fileTabs'
import { resetTextPrefs } from '../src/files/textPrefs'
import { viewerKindOf } from '../src/files/viewers'
import { makeRouter } from '../src/router'
import { session } from '../src/session'
import { fileModeOf, startTabs, tabs, TABS_KEY } from '../src/workspace/tabs'
import { arrive, fakeFile } from './edit-helpers'
import { useFakeCore } from './harness'

useFakeCore()

const MD = '/w/docs/a.md'
let mounted: VueWrapper[] = []
let scope: EffectScope
/** How often what View shows was put in the middle. */
let views = 0

beforeEach(() => {
  vi.useFakeTimers()
  session.phase = 'ready'
  session.signedIn = true
  resetFileTabs()
  resetTextPrefs()
  scope = effectScope(true)
  views = 0
})
afterEach(() => {
  for (const w of mounted.splice(0)) w.unmount()
  scope.stop()
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.restoreAllMocks()
})

const Viewed = defineComponent({
  setup() {
    views++
    return () => h('p', { 'data-test': 'viewed' })
  },
})

const Tab = defineComponent({
  props: { machine: { type: String, required: true }, path: { type: String, required: true } },
  setup: (p) => () => {
    const viewed = viewerKindOf(p.path, 'text') !== 'text' && fileModeOf(p.machine, p.path) === 'view'
    return h(EditFrame, { machine: p.machine, path: p.path }, {
      mode: ({ doc }: { doc: EditDoc }) => h(ModeSwitch, { machine: p.machine, path: p.path, doc }),
      ...(viewed ? { default: () => h(Viewed) } : {}),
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
    expect(has(w, 'viewed')).toBe(true)
    await press(w, 'edit')
    expect(buttons()).toEqual([
      ['View', 'false'],
      ['Edit', 'true'],
    ])
    expect(has(w, 'text-editor')).toBe(true)
    expect(has(w, 'viewed')).toBe(false)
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
    expect(views).toBe(0)
    await type(w, 'a')
    await arrive()
    expect(tabs.value).toEqual(edited)
    expect(has(w, 'text-editor')).toBe(true)

    await type(w, 'b')
    await press(w, 'view')
    expect(has(w, 'viewed')).toBe(true)
    // Its tab gone back to: what the user picked stays.
    mounted.splice(0)[0]!.unmount()
    const back = mount(Tab, { props: { machine: 'local', path: MD } })
    mounted.push(back)
    await arrive()
    expect(has(back, 'viewed')).toBe(true)
  })

  it('is not one that others emptied (V4)', async () => {
    const file = fakeFile(MD, '# One')
    const { w, doc } = await open()
    file.set('')
    await doc.reopenWith('utf-8')
    await arrive()
    expect(doc.text()).toBe('')
    expect(has(w, 'viewed')).toBe(true)
    expect(fileModeOf('local', MD)).toBe('view')
  })
})
