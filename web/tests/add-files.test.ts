// Rows of a file list dropped on a conversation (PRD-70): pictures are read from their machine and
// added as pictures, other files of the conversation's machine are named at the end of the message.
// Making a picture ready is stood in for here: any is sent as it is.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Session } from '../src/api'
import { lockedByCore } from '../src/lock'
import { moveFiles, pendingFiles } from '../src/pendingFiles'
import { openFile } from '../src/workspace/tabs'
import {
  answer,
  calls,
  COMPACT,
  error,
  FakeXhr,
  LAUNCH,
  later,
  open,
  RELOAD,
  RESUME,
  router,
  sessionOf,
  settle,
  useFakeCore,
  wrapper,
} from './harness'
import { Carried, DRAGGED, fire, m1, signedIn } from './tree-helpers'

vi.mock('../src/pictureFile', () => ({ preparePicture: async (file: File) => file }))
vi.mock('../src/workspace/tabs', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/workspace/tabs')>()),
  openFile: vi.fn(),
}))

useFakeCore()

beforeEach(() => {
  vi.stubGlobal('XMLHttpRequest', FakeXhr)
  FakeXhr.all = []
  URL.createObjectURL = () => 'blob:1'
  URL.revokeObjectURL = () => {}
})
afterEach(() => vi.unstubAllGlobals())

const viewOf = (session: Session) => ({
  items: [],
  unavailable: false,
  session,
  pending: [],
  queued: [],
  turnRunning: false,
  seq: 5,
  model: null,
  mode: null,
  models: [],
  modes: [],
})
const BYTES = new Uint8Array([1, 2, 3])
const PROMPTS = 'POST /api/sessions/S1/prompts'
const RAW = (path: string, m = '') => `GET ${m}/api/files/raw?path=${encodeURIComponent(path)}`

async function openS1(over: Partial<Session> = {}) {
  const sessions = [
    sessionOf('S1', { state: 'running', ...over }),
    sessionOf('S2', { state: 'running' }),
  ]
  signedIn(sessions, [{ ...m1, features: [...(m1.features ?? []), 'send-pictures'] }])
  answer('GET /api/machines/m1/api/sessions', {
    status: 200,
    body: { sessions: [], seq: 0, run: 'Ra' },
  })
  answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [] } })
  for (const s of sessions) {
    answer(`GET /api/sessions/${s.id}/items`, { status: 200, body: viewOf(s) })
  }
  answer('GET /api/commands', { status: 200, body: { commands: [COMPACT, RESUME, RELOAD] } })
  answer(PROMPTS, { status: 200, body: { queueId: 'p1' } })
  await open('/sessions/S1')
}

const find = (test: string) => wrapper.find(`[data-test=${test}]`)
const all = (test: string) => wrapper.findAll(`[data-test=${test}]`)
const input = () => find('chat-input')
const typed = () => (input().element as HTMLTextAreaElement).value
const files = () => all('composer-file').map((f) => f.text())
const tiles = () => all('composer-picture').map((t) => t.attributes('data-state'))
const notAdded = () => all('not-added').map((n) => n.text())
const FOLDERS = "Folders can't be added to a message."
const ELSEWHERE = "The agent can't read files on another machine."

/** Drops rows of a file list on the conversation. */
async function drop(paths: string[], { machine = 'local', dirs = [] as string[] } = {}) {
  const carried = new Carried()
  carried.setData(DRAGGED, JSON.stringify({ machine, paths, ...(dirs.length ? { dirs } : {}) }))
  const area = find('conversation').element
  fire(area, 'dragover', carried)
  await settle()
  const told = find('drop-pictures').exists() ? find('drop-pictures').text() : null
  fire(area, 'drop', carried)
  await settle()
  return { effect: carried.dropEffect, told }
}
async function send() {
  await input().trigger('keydown', { key: 'Enter' })
  await settle()
}
const prompts = () =>
  calls.filter((c) => c.path.endsWith('/prompts')).map((c) => JSON.parse(c.body!))
async function uploaded(n: number, c: string) {
  FakeXhr.all[n]!.respond(200, { id: `${c.repeat(64)}.png` })
  await settle()
}

describe('files (V4)', () => {
  it('are named over the field, once each, and copied, not moved', async () => {
    await openS1()
    await input().setValue('look')
    expect(await drop(['/w/a.log'])).toEqual({ effect: 'copy', told: 'Drop files here' })
    expect(find('drop-pictures').exists()).toBe(false)
    await drop(['/w/b.log', '/w/a.log', '/w/b.log'])
    expect(files()).toEqual(['a.log', 'b.log'])
    expect([typed(), notAdded()]).toEqual(['look', []])
    expect(document.activeElement).toBe(input().element)
    const link = all('message-file')[1]!
    expect(link.attributes('data-tip')).toBe('/w/b.log')
    await link.trigger('click')
    expect(vi.mocked(openFile).mock.calls.at(-1)!.slice(0, 2)).toEqual(['local', '/w/b.log'])
    await send()
    expect(prompts()).toEqual([{ text: 'look\n\n[File: /w/a.log]\n[File: /w/b.log]' }])
    expect([typed(), files()]).toEqual(['', []])
  })

  it('something else with that type is nothing', async () => {
    await openS1()
    const carried = new Carried()
    carried.setData(DRAGGED, '{"machine":1}')
    fire(find('conversation').element, 'drop', carried)
    await settle()
    expect(files()).toEqual([])
  })
})

describe('pictures (V5)', () => {
  it('are read from their machine, this or another, and sent as pictures', async () => {
    await openS1()
    answer(RAW('/w/a.PNG'), { status: 200, raw: BYTES })
    answer(RAW('/r/b.jpeg', '/api/machines/m1'), { status: 200, raw: BYTES })
    await drop(['/w/a.PNG'])
    await drop(['/r/b.jpeg'], { machine: 'm1' })
    expect([tiles(), files(), notAdded()]).toEqual([['adding', 'adding'], [], []])
    expect(FakeXhr.all.map((x) => x.url)).toEqual(['/api/attachments', '/api/attachments'])
    await uploaded(0, 'a')
    await uploaded(1, 'b')
    await send()
    expect(prompts()).toEqual([
      { text: '', pictures: [`${'a'.repeat(64)}.png`, `${'b'.repeat(64)}.png`] },
    ])
  })

  it('no more than five', async () => {
    await openS1()
    const six = [1, 2, 3, 4, 5, 6].map((n) => `/w/${n}.gif`)
    for (const path of six) answer(RAW(path), { status: 200, raw: BYTES })
    await drop(six)
    expect(tiles()).toHaveLength(5)
    expect(find('too-many-pictures').text()).toBe('A message can have 5 pictures.')
  })

  it('one that cannot be read says why, and is read again on Retry', async () => {
    await openS1()
    answer(RAW('/w/a.webp'), error(404, 'NOT_FOUND', 'It is gone.'), { status: 200, raw: BYTES })
    await drop(['/w/a.webp'])
    expect(tiles()).toEqual(['failed'])
    expect(find('picture-error').text()).toContain("Couldn't add a.webp: It is gone.")
    await find('retry-picture').trigger('click')
    await settle()
    expect(tiles()).toEqual(['adding'])
    await uploaded(0, 'a')
    expect(tiles()).toEqual(['ready'])
  })

  it('a core that does not answer is said on the picture only', async () => {
    await openS1()
    answer(RAW('/w/a.png'), 'network-error')
    await drop(['/w/a.png'])
    expect(tiles()).toEqual(['failed'])
    expect(find('retry-picture').exists()).toBe(true)
    expect(input().exists()).toBe(true)
  })
})

describe('what cannot be added (V6)', () => {
  it('says why, and the others are added', async () => {
    await openS1()
    await drop(['/w/docs.png', '/w/a.log'], { dirs: ['/w/docs.png'] })
    expect([files(), tiles(), notAdded()]).toEqual([['a.log'], [], [FOLDERS]])
    answer(RAW('/r/b.png', '/api/machines/m1'), { status: 200, raw: BYTES })
    await drop(['/r/x', '/r/b.log', '/r/b.png'], { machine: 'm1', dirs: ['/r/x'] })
    expect([files(), tiles(), notAdded()]).toEqual([['a.log'], ['adding'], [FOLDERS, ELSEWHERE]])
    await drop(['/w/c.log'])
    expect([files(), notAdded()]).toEqual([['a.log', 'c.log'], []])
  })
})

describe('files not sent yet (V7)', () => {
  it('one taken off is not sent, and the focus goes to the next button, then the field', async () => {
    await openS1()
    await drop(['/w/a.log', '/w/b.log', '/w/c.log'])
    await all('remove-file')[1]!.trigger('click')
    await settle()
    expect(document.activeElement).toBe(all('remove-file')[1]!.element)
    await send()
    expect(prompts()).toEqual([{ text: '[File: /w/a.log]\n[File: /w/c.log]' }])
    await drop(['/w/a.log'])
    await find('remove-file').trigger('click')
    await settle()
    expect(files()).toEqual([])
    expect(document.activeElement).toBe(input().element)
  })

  it('from a picture the focus goes on to a file', async () => {
    await openS1()
    answer(RAW('/w/a.png'), { status: 200, raw: BYTES })
    await drop(['/w/a.png', '/w/b.log'])
    await find('remove-picture').trigger('click')
    await settle()
    expect(document.activeElement).toBe(find('remove-file').element)
  })

  it('stay with their conversation, and go on locking', async () => {
    await openS1()
    await drop(['/w/a.log', '/w/x'], { dirs: ['/w/x'] })
    await router.push('/sessions/S2')
    await settle()
    expect([files(), notAdded()]).toEqual([[], []])
    await router.push('/sessions/S1')
    await settle()
    expect(files()).toEqual(['a.log'])
    moveFiles('local/S1', 'local/S2')
    expect([pendingFiles('local/S1'), pendingFiles('local/S2')]).toEqual([[], ['/w/a.log']])
    lockedByCore()
    await settle()
    expect(pendingFiles('local/S2')).toEqual([])
  })

  it('stay when sending fails, and only those sent go', async () => {
    await openS1()
    const second = later()
    answer(PROMPTS, error(409, 'SESSION_ENDED', 'This session has ended.'), second.reply)
    await drop(['/w/a.log'])
    await input().setValue('look')
    await send()
    expect(find('send-error').text()).toBe('This session has ended.')
    expect([typed(), files()]).toEqual(['look', ['a.log']])
    await send()
    await drop(['/w/late.log'])
    second.give({ status: 200, body: { queueId: 'p1' } })
    await settle()
    expect(files()).toEqual(['late.log'])
  })
})

describe('a command (V8)', () => {
  it.each([
    '/compact',
    '/reload',
  ])('%s does not go with a file, and says why until it is taken off', async (command) => {
    await openS1()
    await drop(['/w/a.log'])
    await input().setValue(command)
    await settle()
    await send()
    expect(find('send-error').text()).toBe('Remove the pictures and files to run a command.')
    expect(calls.filter((c) => c.method === 'POST' && c.path.includes('S1'))).toEqual([])
    expect([typed(), files()]).toEqual([command, ['a.log']])
    await find('remove-file').trigger('click')
    await settle()
    expect(find('send-error').exists()).toBe(false)
  })

  it('run by the web app leaves nothing said of what was not added', async () => {
    await openS1()
    await drop(['/w/x'], { dirs: ['/w/x'] })
    expect(notAdded()).toEqual([FOLDERS])
    await input().setValue('/plugins')
    await settle()
    await send()
    expect([typed(), notAdded()]).toEqual(['', []])
  })
})

describe('a conversation that is only read (V9)', () => {
  it("another Hub's takes nothing", async () => {
    answer('GET /api/launches', { status: 200, body: { owners: [] } })
    await openS1({ owner: LAUNCH })
    expect(input().exists()).toBe(false)
    expect(await drop(['/w/a.log'])).toEqual({ effect: 'none', told: null })
    expect(pendingFiles('local/S1')).toEqual([])
  })

  it('nor does one that ended', async () => {
    await openS1({ state: 'ended' })
    expect(await drop(['/w/a.log'])).toEqual({ effect: 'none', told: null })
    expect(pendingFiles('local/S1')).toEqual([])
  })
})

describe('a machine whose Hub takes no pictures', () => {
  it('gets a picture as a file', async () => {
    signedIn([sessionOf('S1')], [{ ...m1 }])
    const s = sessionOf('S9', { state: 'running', owner: LAUNCH })
    answer('GET /api/machines/m1/api/commands', { status: 200, body: { commands: [] } })
    answer('GET /api/machines/m1/api/sessions', {
      status: 200,
      body: { sessions: [s], seq: 0, run: 'Ra' },
    })
    answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [] } })
    answer('GET /api/launches', { status: 200, body: { owners: [LAUNCH] } })
    answer('GET /api/machines/m1/api/sessions/S9/items', { status: 200, body: viewOf(s) })
    await open('/m/m1/sessions/S9')
    await drop(['/r/a.png'], { machine: 'm1' })
    expect([files(), tiles()]).toEqual([['a.png'], []])
    await drop(['/w/b.png'])
    expect([files(), notAdded()]).toEqual([['a.png'], [ELSEWHERE]])
  })
})
