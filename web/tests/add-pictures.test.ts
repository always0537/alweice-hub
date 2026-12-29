// Adding pictures to a message (PRD-51): pasted, dropped and, on a phone or tablet, chosen with the
// button (PRD-70), uploaded as they are added, and sent with the text or alone. Making a picture
// ready is stood in for here: a file named `bad…` cannot be opened, any other is sent as it is.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { lockedByCore } from '../src/lock'
import { pendingPictures } from '../src/pendingPictures'
import { TAB_TYPE } from '../src/workspace/tabDrag'
import {
  answer,
  calls,
  COMPACT,
  error,
  FakeXhr,
  later,
  open,
  RESUME,
  router,
  sessionOf,
  setTouchPrimary,
  settle,
  useFakeCore,
  wrapper,
  LAUNCH,
} from './harness'
import { m1, remote, signedIn } from './tree-helpers'

vi.mock('../src/pictureFile', () => ({
  preparePicture: async (file: File) => {
    if (file.name.startsWith('bad')) throw new Error('not openable')
    return file
  },
}))

useFakeCore()

const revoked: string[] = []
beforeEach(() => {
  vi.stubGlobal('XMLHttpRequest', FakeXhr)
  FakeXhr.all = []
  let n = 0
  revoked.length = 0
  URL.createObjectURL = () => `blob:${++n}`
  URL.revokeObjectURL = (url) => void revoked.push(url)
})
afterEach(() => vi.unstubAllGlobals())

const liveView = (id: string) => ({
  items: [],
  unavailable: false,
  session: sessionOf(id, { state: 'running' }),
  pending: [],
  queued: [],
  turnRunning: false,
  seq: 5,
  model: null,
  mode: null,
  models: [],
  modes: [],
})
const PROMPTS = 'POST /api/sessions/S1/prompts'

/** S1 and S2 running, S1 shown. */
async function openS1() {
  signedIn([sessionOf('S1', { state: 'running' }), sessionOf('S2', { state: 'running' })])
  for (const id of ['S1', 'S2']) {
    answer(`GET /api/sessions/${id}/items`, { status: 200, body: liveView(id) })
  }
  answer('GET /api/commands', { status: 200, body: { commands: [COMPACT, RESUME] } })
  answer(PROMPTS, { status: 200, body: { queueId: 'p1' } })
  await open('/sessions/S1')
}

const png = (name = 'a.png') => new File([name], name, { type: 'image/png' })
const idOf = (c: string) => `${c.repeat(64)}.png`

const find = (test: string) => wrapper.find(`[data-test=${test}]`)
const input = () => find('chat-input')
const tiles = () => wrapper.findAll('[data-test=composer-picture]').map((t) => t.attributes('data-state'))
const errors = () => wrapper.findAll('[data-test=picture-error]').map((e) => e.text())
const canSend = () => find('send').attributes('disabled') === undefined
const typed = () => (input().element as HTMLTextAreaElement).value

function fire(el: Element, type: string, field: string, data: Record<string, unknown>) {
  const e = new Event(type, { bubbles: true, cancelable: true })
  Object.defineProperty(e, field, { value: { dropEffect: 'none', files: [], ...data } })
  el.dispatchEvent(e)
  return e
}
async function paste(text: string, files: File[]) {
  const e = fire(input().element, 'paste', 'clipboardData', { getData: () => text, files })
  await settle()
  return e
}
const add = (...files: File[]) => paste('', files)
async function choose(...files: File[]) {
  const el = find('picture-input').element
  Object.defineProperty(el, 'files', { value: files, configurable: true })
  Object.defineProperty(el, 'value', { value: '', writable: true, configurable: true })
  el.dispatchEvent(new Event('change'))
  await settle()
}
/** Answers the `n`th upload. */
async function uploaded(n: number, c: string) {
  FakeXhr.all[n]!.respond(200, { id: idOf(c) })
  await settle()
}
async function send() {
  await input().trigger('keydown', { key: 'Enter' })
  await settle()
}
const prompts = () =>
  calls.filter((c) => c.path.endsWith('/prompts')).map((c) => JSON.parse(c.body!))

describe('pasting (V1)', () => {
  it('a picture alone is added', async () => {
    await openS1()
    expect((await paste('', [png()])).defaultPrevented).toBe(true)
    expect(tiles()).toEqual(['adding'])
    const x = FakeXhr.last()
    expect([x.method, x.url]).toEqual(['PUT', '/api/attachments'])
    expect(x.headers['X-Alweice-Upload']).toBe('1')
  })
  it('text, with or without a picture of it, is pasted as text', async () => {
    await openS1()
    expect((await paste('words', [])).defaultPrevented).toBe(false)
    expect((await paste('words', [png()])).defaultPrevented).toBe(false)
    expect(tiles()).toEqual([])
  })
  it('a file that is no picture is left to the browser', async () => {
    await openS1()
    const e = await paste('', [new File(['x'], 'a.txt', { type: 'text/plain' })])
    expect(e.defaultPrevented).toBe(false)
    expect(tiles()).toEqual([])
  })
})

describe('dropping (V2)', () => {
  const area = () => find('conversation').element
  const drag = async (type: string, types: string[], files: File[] = []) => {
    const e = fire(area(), type, 'dataTransfer', { types, files, getData: () => '' })
    await settle()
    return e
  }

  it('files are taken, and the conversation says so meanwhile', async () => {
    await openS1()
    const over = await drag('dragover', ['Files'])
    expect(over.defaultPrevented).toBe(true)
    expect((over as DragEvent).dataTransfer!.dropEffect).toBe('copy')
    expect(find('drop-pictures').text()).toBe('Drop pictures here')
    await drag('dragleave', ['Files'])
    expect(find('drop-pictures').exists()).toBe(false)
    await drag('dragover', ['Files'])
    await drag('drop', ['Files'], [png(), png('b.png')])
    expect(find('drop-pictures').exists()).toBe(false)
    expect(tiles()).toEqual(['adding', 'adding'])
  })
  it('a tab and a row of a file list are not', async () => {
    await openS1()
    for (const types of [[TAB_TYPE], ['application/x-alweice-files', 'text/plain']]) {
      const over = await drag('dragover', types)
      expect((over as DragEvent).dataTransfer!.dropEffect).not.toBe('copy')
      expect(find('drop-pictures').exists()).toBe(false)
      await drag('drop', types)
      expect(tiles()).toEqual([])
    }
  })
})

describe('the picture button (PRD-70)', () => {
  it('is not there on a computer', async () => {
    await openS1()
    expect(find('add-pictures').exists()).toBe(false)
    expect(find('picture-input').exists()).toBe(false)
  })
  it('on touch adds the files chosen, and has the focus once the last one is taken off', async () => {
    setTouchPrimary(true)
    await openS1()
    const opened = vi.spyOn(find('picture-input').element as HTMLInputElement, 'click')
    await find('add-pictures').trigger('click')
    expect(opened).toHaveBeenCalledOnce()
    await choose(png(), png('b.png'))
    expect(tiles()).toEqual(['adding', 'adding'])
    for (let left = 2; left > 0; left--) {
      await find('remove-picture').trigger('click')
      await settle()
    }
    expect(tiles()).toEqual([])
    expect(document.activeElement).toBe(find('add-pictures').element)
  })
})

describe('the pictures over the field (V3, V4)', () => {
  it('nothing is sent while one is uploaded', async () => {
    await openS1()
    await add(png())
    await input().setValue('look')
    expect(canSend()).toBe(false)
    await send()
    expect(prompts()).toEqual([])
    await uploaded(0, 'a')
    expect(tiles()).toEqual(['ready'])
    expect(wrapper.get('[data-test=composer-picture] img').attributes('alt')).toBe('Picture 1')
    expect(canSend()).toBe(true)
  })
  it('one the browser cannot open says so, and can only be taken off', async () => {
    await openS1()
    await add(new File(['x'], 'bad.heic', { type: 'image/heic' }))
    expect(tiles()).toEqual(['failed'])
    expect(errors()).toEqual(['bad.heic is not a picture this browser can open.'])
    expect(find('retry-picture').exists()).toBe(false)
    expect(FakeXhr.all).toEqual([])
    await input().setValue('look')
    expect(canSend()).toBe(false)
    await find('remove-picture').trigger('click')
    await settle()
    expect(tiles()).toEqual([])
    expect(document.activeElement).toBe(input().element)
    expect(canSend()).toBe(true)
  })
  it('one that could not be uploaded says why, and can be tried again', async () => {
    await openS1()
    await add(png())
    FakeXhr.last().respond(507, { error: { code: 'DISK_FULL', message: 'The disk is full.' } })
    await settle()
    expect(tiles()).toEqual(['failed'])
    expect(errors()[0]).toContain("Couldn't add a.png: The disk is full.")
    await find('retry-picture').trigger('click')
    expect(tiles()).toEqual(['adding'])
    await uploaded(1, 'a')
    expect(tiles()).toEqual(['ready'])
    expect(errors()).toEqual([])
  })
  it('one taken off is not sent, also when its upload ends later', async () => {
    await openS1()
    await add(png(), png('b.png'), png('c.png'))
    await uploaded(0, 'a')
    await uploaded(2, 'c')
    const buttons = wrapper.findAll('[data-test=remove-picture]')
    expect(buttons[1]!.attributes('aria-label')).toBe('Remove picture')
    await buttons[1]!.trigger('click')
    await settle()
    expect(document.activeElement).toBe(wrapper.findAll('[data-test=remove-picture]')[1]!.element)
    await uploaded(1, 'b')
    await send()
    expect(prompts()).toEqual([{ text: '', pictures: [idOf('a'), idOf('c')] }])
    expect(revoked).toHaveLength(3)
  })
  it('a sixth is left out, and the limit is told until there is room', async () => {
    await openS1()
    await add(...[1, 2, 3, 4].map((n) => png(`${n}.png`)))
    expect(find('too-many-pictures').exists()).toBe(false)
    await add(png('5.png'), png('6.png'))
    expect(tiles()).toHaveLength(5)
    expect(find('too-many-pictures').text()).toBe('A message can have 5 pictures.')
    await find('remove-picture').trigger('click')
    await settle()
    expect(find('too-many-pictures').exists()).toBe(false)
  })
})

describe('sending (V5)', () => {
  it('goes with pictures alone, and with text', async () => {
    await openS1()
    await add(png())
    await uploaded(0, 'a')
    await send()
    expect(tiles()).toEqual([])
    await add(png())
    await uploaded(1, 'b')
    await input().setValue('look')
    await send()
    await input().setValue('no picture')
    await send()
    expect(prompts()).toEqual([
      { text: '', pictures: [idOf('a')] },
      { text: 'look', pictures: [idOf('b')] },
      { text: 'no picture' },
    ])
  })
  it('names the same picture added twice once', async () => {
    await openS1()
    await add(png(), png())
    await uploaded(0, 'a')
    await uploaded(1, 'a')
    await send()
    expect(prompts()).toEqual([{ text: '', pictures: [idOf('a')] }])
    expect(tiles()).toEqual([])
  })
  it.each([
    ['/compact', 0],
    ['/resume', 0],
    ['/resume', 1],
    ['/plugins', 0],
  ])('%s does not go with pictures, and says why (%i to go back to)', async (command, count) => {
    await openS1()
    const cwd = encodeURIComponent(sessionOf('S1').cwd)
    answer(`GET /api/agents/A1/existing-sessions?cwd=${cwd}&session=S1`, {
      status: 200,
      body: { sessions: [{ agentSessionId: 'x1', title: 'Old', updatedAt: 1 }].slice(0, count) },
    })
    await add(png())
    await uploaded(0, 'a')
    await input().setValue(command)
    await settle()
    expect(wrapper.findAll('[id*=earlier-option]')).toHaveLength(count)
    await send()
    expect(find('send-error').text()).toBe('Remove the pictures and files to run a command.')
    expect(calls.filter((c) => c.method === 'POST' && /S1|import/.test(c.path))).toEqual([])
    expect(wrapper.find('dialog').exists()).toBe(false)
    expect([typed(), tiles()]).toEqual([command, ['ready']])
    await find('remove-picture').trigger('click')
    await settle()
    expect(find('send-error').exists()).toBe(false)
  })
})

describe('each conversation has its own (V6)', () => {
  const go = async (id: string) => {
    await router.push(`/sessions/${id}`)
    await settle()
  }

  it('they are there again on coming back, and go on locking', async () => {
    await openS1()
    await add(png())
    await go('S2')
    expect(tiles()).toEqual([])
    // Uploaded meanwhile.
    await uploaded(0, 'a')
    await add(png('b.png'), png('c.png'))
    await go('S1')
    expect(tiles()).toEqual(['ready'])
    await go('S2')
    expect(tiles()).toEqual(['adding', 'adding'])
    lockedByCore()
    await settle()
    expect([pendingPictures('local/S1'), pendingPictures('local/S2')]).toEqual([[], []])
    expect(revoked).toHaveLength(3)
  })
  it('text and pictures stay when sending fails', async () => {
    await openS1()
    answer(PROMPTS, error(409, 'SESSION_ENDED', 'This session has ended.'))
    await add(png())
    await uploaded(0, 'a')
    await input().setValue('look')
    await send()
    expect(find('send-error').text()).toBe('This session has ended.')
    expect([typed(), tiles()]).toEqual(['look', ['ready']])
  })
  it('only those sent go, also when another conversation is shown by then', async () => {
    await openS1()
    const sent = later()
    answer(PROMPTS, sent.reply)
    await add(png())
    await uploaded(0, 'a')
    await input().setValue('look')
    await send()
    // Added after it was sent.
    await add(png('late.png'))
    await go('S2')
    await add(png('b.png'))
    await input().setValue('other')
    sent.give({ status: 200, body: { queueId: 'p1' } })
    await settle()
    expect([typed(), tiles()]).toEqual(['other', ['adding']])
    await go('S1')
    expect(typed()).toBe('')
    expect(pendingPictures('local/S1').map((p) => p.name)).toEqual(['late.png'])
  })
  it('one the core no longer has can be uploaded again', async () => {
    await openS1()
    answer(
      PROMPTS,
      error(409, 'PICTURE_GONE', 'A picture is no longer there. Add it again.'),
      { status: 200, body: { queueId: 'p1' } },
    )
    await add(png())
    await uploaded(0, 'a')
    await send()
    expect(tiles()).toEqual(['failed'])
    expect(canSend()).toBe(false)
    await find('retry-picture').trigger('click')
    await uploaded(1, 'a')
    await send()
    expect(prompts()).toHaveLength(2)
    expect(tiles()).toEqual([])
  })
})

describe('another machine (V9)', () => {
  const openRemote = async (features: string[]) => {
    remote({ features })
    const s = sessionOf('S9', { state: 'running', owner: LAUNCH })
    answer('GET /api/machines/m1/api/commands', { status: 200, body: { commands: [] } })
    answer('GET /api/machines/m1/api/sessions', {
      status: 200,
      body: { sessions: [s], seq: 0, run: 'Ra' },
    })
    answer('GET /api/launches', { status: 200, body: { owners: [LAUNCH] } })
    answer('GET /api/machines/m1/api/sessions/S9/items', {
      status: 200,
      body: { ...liveView('S9'), session: s },
    })
    await open('/m/m1/sessions/S9')
  }

  it('whose Hub does not take pictures has no button, and takes none', async () => {
    // A computer has no button anyway.
    setTouchPrimary(true)
    await openRemote(['files', 'files-manage'])
    expect(input().exists()).toBe(true)
    expect(find('add-pictures').exists()).toBe(false)
    expect((await paste('', [png()])).defaultPrevented).toBe(false)
    const over = fire(find('conversation').element, 'dragover', 'dataTransfer', { types: ['Files'] })
    await settle()
    expect((over as DragEvent).dataTransfer!.dropEffect).toBe('none')
    fire(find('conversation').element, 'drop', 'dataTransfer', { types: ['Files'], files: [png()] })
    await settle()
    expect(find('drop-pictures').exists()).toBe(false)
    expect(pendingPictures('m1/S9')).toEqual([])
  })
  it('whose Hub does gets them, once more after its sign-in', async () => {
    await openRemote([...(m1.features ?? []), 'send-pictures'])
    await add(png())
    const url = '/api/machines/m1/api/attachments'
    expect(FakeXhr.last().url).toBe(url)
    FakeXhr.last().respond(424, { error: { code: 'MACHINE_UNREACHABLE', message: 'Offline.' } })
    await settle()
    expect(tiles()).toEqual(['adding'])
    expect(FakeXhr.all.map((x) => x.url)).toEqual([url, url])
    await uploaded(1, 'a')
    expect(tiles()).toEqual(['ready'])
  })
})
