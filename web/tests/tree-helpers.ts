// What the tests of the tree's menu and its actions (PRD-38 S6a) share: a conversation in `/w/p`
// on this machine or on machine m1, its folder's pages, finding rows and the menu, a paste job, and
// dragging rows.
import type { MachineView, Session } from '../src/api'
import type { DirEntry } from '../src/files/api'
import type { Job } from '../src/files/jobs'
import { openRightPanel } from '../src/workspace/layout'
import { answer, calls, lastSocket, open, sessionOf, settle, state, wrapper } from './harness'

const at = (m: string) => (m === 'local' ? '' : `/api/machines/${m}`)
export const LIST = (path: string, offset = 0, m = 'local') =>
  `GET ${at(m)}/api/files/list?path=${encodeURIComponent(path)}&offset=${offset}`

export const dir = (name: string, over: Partial<DirEntry> = {}): DirEntry => ({
  name,
  kind: 'dir',
  hidden: false,
  lock: null,
  inside: false,
  ...over,
})
export const file = (name: string, over: Partial<DirEntry> = {}): DirEntry => ({
  name,
  kind: 'file',
  hidden: false,
  lock: null,
  ...over,
})

export const page = (
  path: string,
  entries: DirEntry[],
  over: { parent?: string | null; lock?: 'inside' | null; mtime?: number } = {},
) => ({
  status: 200,
  body: {
    path,
    parent: over.parent === undefined ? '/' : over.parent,
    roots: ['/'],
    total: entries.length,
    offset: 0,
    entries,
    mtime: over.mtime ?? 1,
    lock: over.lock ?? null,
    selfLock: null,
  },
})

const stat = (...items: unknown[]) => ({ status: 200, body: { items } })
const watching = (...paths: string[]) => ({
  status: 200,
  body: { lease: 'L1', watching: paths, fallback: [] },
})

export const S1 = sessionOf('S1', { cwd: '/w/p' })

export const m1: MachineView = {
  id: 'm1',
  name: 'B',
  target: 'wc@b',
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.9.0',
  remoteApi: 1,
  features: ['files', 'files-manage'],
}

/** Signed in, conversation S1 in `/w/p` here, `machines` known; the watch says nothing changed. */
export function signedIn(sessions: Session[] = [S1], machines: MachineView[] = []) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  answer('GET /api/machines', { status: 200, body: { machines, configHosts: [] } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
  answer('POST /api/files/watch', watching('/w/p'))
  answer('POST /api/files/stat', stat({ path: '/w/p', kind: 'dir', mtime: 1 }))
}

/** Machine m1 as `over` says, holding conversation S9 in `/r/x`. */
export function remote(over: Partial<MachineView> = {}) {
  signedIn([S1], [{ ...m1, ...over }])
  answer('GET /api/machines/m1/api/sessions', {
    status: 200,
    body: { sessions: [sessionOf('S9', { cwd: '/r/x' })], seq: 0, run: 'Ra' },
  })
  answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [] } })
  answer('GET /api/machines/m1/api/sessions/S9/items', 'pending')
  answer('POST /api/machines/m1/api/files/watch', watching('/r/x'))
  answer(
    'POST /api/machines/m1/api/files/stat',
    stat({ path: '/r/x', kind: 'dir', mtime: 1 }),
  )
}

/** The event socket open, as the core says hello. */
export async function hello(machines: Record<string, string> = { m1: 'Ra' }) {
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines },
  })
  await settle()
}

export async function openPanel(path = '/sessions/S1') {
  await open(path)
  openRightPanel()
  await settle()
}

/** File list `id` as the files panel draws it, from its left edge to its own bottom. */
export const listOf = (id: string) => wrapper.get(`[data-test=file-pane][data-pane="${id}"]`)
export type List = ReturnType<typeof listOf>

/** The name of a button that is only an icon. */
export const iconName = (b: Pick<List, 'text' | 'find' | 'attributes'>) => {
  if (b.text() !== '' || !b.find('svg').exists()) throw new Error(`not an icon: ${b.text()}`)
  return b.attributes('aria-label')
}

/** The buttons of a row at the top of a list: not the machine's, nor those in what drops down. */
export const topIcons = (row: Pick<List, 'findAll'>) =>
  row
    .findAll('button')
    .filter((b) => b.element.closest('[data-test=panel-machine], [popover]') === null)

export const byTest = (t: string) => wrapper.find(`[data-test=${t}]`)
export const rows = () => wrapper.findAll('[data-test=tree-row]')
export const names = () => rows().map((r) => r.find('[data-test=tree-name]').text())
export const rowOf = (path: string) =>
  wrapper.get(`[data-test=tree-row][data-path="${path.replace(/\\/g, '\\\\')}"]`)
export const itemOf = (path: string) => rowOf(path).get('[data-test=tree-item]')
export const listed = (key: string) => calls.filter((c) => `${c.method} ${c.path}` === key).length
export const sent = (key: string) =>
  calls.filter((c) => `${c.method} ${c.path}` === key).map((c) => JSON.parse(c.body ?? 'null'))

export const menu = () => wrapper.get('[data-test=row-menu]')
export const menuOpen = () => wrapper.find('[data-test=row-menu]').attributes('data-open') === 'true'
export const menuItems = () =>
  wrapper.findAll('[data-test=row-menu] [role=menuitem]').map((i) => i.text())
/** The lines of the open menu that say why items are missing. */
export const menuNotes = () =>
  wrapper.findAll('[data-test=row-menu] [data-test=row-menu-note]').map((n) => n.text())
export const menuItem = (label: string) => {
  const item = wrapper
    .findAll('[data-test=row-menu] [role=menuitem]')
    .find((i) => i.text() === label)
  if (!item) throw new Error(`no menu item ${label}`)
  return item
}

export async function openMenu(path: string) {
  await rowOf(path).get('[data-test=tree-menu]').trigger('click')
  await settle()
}

export async function pick(label: string) {
  await menuItem(label).trigger('click')
  await settle()
}

/** A paste job just started. */
export const job = (over: Partial<Job> = {}): Job => ({
  id: 'J1',
  op: 'move',
  dest: '/w/p/docs',
  state: 'checking',
  conflicts: [],
  done: 0,
  ok: 0,
  total: 0,
  bytes: 0,
  totalBytes: 0,
  current: null,
  results: [],
  at: 1,
  ...over,
})

/** The type rows dragged in a file list carry. */
export const DRAGGED = 'application/x-alweice-paths'

/** A browser's DataTransfer, which jsdom does not have: not readable while dragged over something. */
export class Carried {
  data = new Map<string, string>()
  readable = true
  effectAllowed = 'uninitialized'
  dropEffect = 'none'
  // No files: the upload, given what is dragged as `Files`, finds nothing to send.
  items = []
  files = []
  get types() {
    return [...this.data.keys()]
  }
  setData(type: string, value: string) {
    this.data.set(type, value)
  }
  getData(type: string) {
    return this.readable ? (this.data.get(type) ?? '') : ''
  }
}

/** The drag event `type` on `el`, carrying `carried`. */
export function fire(el: Element, type: string, carried: Carried, over: MouseEventInit = {}) {
  const e = new MouseEvent(type, { bubbles: true, cancelable: true, ...over })
  carried.readable = type === 'dragstart' || type === 'drop'
  Object.defineProperty(e, 'dataTransfer', { value: carried })
  el.dispatchEvent(e)
  return e
}
