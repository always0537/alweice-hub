// A file being edited, put together as its tab does (PRD-40): the frame, with the bars above it and,
// while comparing, the comparison in place of the editor.
import { mount, type VueWrapper } from '@vue/test-utils'
import { EditorView } from '@codemirror/view'
import { afterEach, beforeEach, vi } from 'vitest'
import { defineComponent, h, nextTick } from 'vue'
import CompareView from '../src/components/files/CompareView.vue'
import EditBars from '../src/components/files/EditBars.vue'
import EditFrame from '../src/components/files/EditFrame.vue'
import { resetKeepalive } from '../src/files/edit/api'
import { comparing } from '../src/files/edit/compare'
import { type EditDoc, openEdit } from '../src/files/edit/edits'
import { resetFileTabs } from '../src/files/fileTabs'
import { resetTextPrefs } from '../src/files/textPrefs'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import { arrive } from './edit-helpers'
import { box, filesChanged, openEvents } from './file-tab-helpers'
import { answer, state, useFakeCore } from './harness'

export const PATH = '/w/a.txt'

const Tab = defineComponent({
  props: { machine: { type: String, required: true }, path: { type: String, required: true } },
  setup(props) {
    const file = openEdit(props.machine, props.path)
    const bars = ({ doc }: { doc: EditDoc }) => [h(EditBars, { ...props, doc })]
    const middle = ({ doc }: { doc: EditDoc }) => [h(CompareView, { ...props, doc })]
    return () =>
      h(EditFrame, { ...props }, comparing(file) ? { bars, default: middle } : { bars })
  },
})
export type View = VueWrapper

let mounted: View[] = []

/** What every test here starts from: a fake core and clock, signed in, the events coming. */
export function useEditViews() {
  useFakeCore()
  beforeEach(() => {
    vi.useFakeTimers()
    session.phase = 'ready'
    session.signedIn = true
    resetKeepalive()
    resetFileTabs()
    resetTextPrefs()
    answer('GET /api/auth/state', state(true, true))
    openEvents()
  })
  afterEach(() => {
    for (const w of mounted) w.unmount()
    mounted = []
    document.body.innerHTML = ''
    vi.useRealTimers()
    vi.restoreAllMocks()
  })
}

export async function open(m = 'local', path = PATH): Promise<{ w: View; doc: EditDoc }> {
  const w = mount(Tab, { props: { machine: m, path }, attachTo: document.body }) as View
  mounted.push(w)
  await arrive()
  return { w, doc: openEdit(m, path) }
}

/** Machine `m1`, connected and able to edit unless `over` says otherwise. */
export async function machine(over: Parameters<typeof box>[0] = {}) {
  machinesState.list = [box({ features: ['files', 'files-edit'], ...over })]
  machinesState.order = ['local', 'm1']
  machinesState.loaded = true
  await arrive()
}

export const has = (w: View, name: string) => w.find(`[data-test=${name}]`).exists()
export const button = (w: View, name: string) =>
  w.get<HTMLButtonElement>(`[data-test=${name}]`).element

export async function press(w: View, name: string) {
  button(w, name).focus()
  button(w, name).click()
  await arrive()
}

/** Every row of the bar: its text, and its buttons. */
export const rowsOf = (w: View) =>
  w.findAll('[data-test=edit-bar] > div').map((row) => [
    row.get('p').text(),
    ...row.findAll('button').map((b) => b.text()),
  ])

export const contentOf = (w: View) =>
  w.get('[data-test=text-editor]').element.shadowRoot!.querySelector<HTMLElement>('.cm-content')!
export const viewOf = (w: View) => EditorView.findFromDOM(contentOf(w))!
export const inEditor = (w: View) =>
  w.get('[data-test=text-editor]').element.shadowRoot!.activeElement === contentOf(w)

export async function type(w: View, insert: string) {
  viewOf(w).dispatch({
    changes: { from: viewOf(w).state.doc.length, insert },
    userEvent: 'input.type',
  })
  await nextTick()
}

export async function pause(ms = 1000) {
  await vi.advanceTimersByTimeAsync(ms)
  await arrive()
}

/** The watch says that the file changed. */
export async function heard(path = PATH) {
  filesChanged(path)
  await arrive()
}
