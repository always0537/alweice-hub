import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView } from '../src/api'
import { resetKeepalive } from '../src/files/edit/api'
import type { TabPack } from '../src/workspace/pack'
import type { Tab } from '../src/workspace/tabs'
import { type FakeFile, fakeFile, typeAtEnd } from './edit-helpers'
import {
  arrive,
  closeWindows,
  fakeBrowser,
  kept,
  openWindow,
  PATH,
  wait,
  type Win,
} from './edit-windows-helpers'
import { box } from './file-tab-helpers'
import { answer, state, useFakeCore } from './harness'

useFakeCore()

const REMOTE = `m1 ${PATH}`
const KEY = `file\u0000m1\u0000${PATH}`
let file: FakeFile

beforeEach(() => {
  fakeBrowser()
  resetKeepalive()
  answer('GET /api/auth/state', state(true, true))
})
afterEach(() => {
  closeWindows()
  vi.restoreAllMocks()
})

type Packing = Win & typeof import('../src/workspace/pack')
async function started(w: Win, machine: Partial<MachineView> = {}): Promise<Packing> {
  const pack = await import('../src/workspace/pack')
  w.machine([box(machine)])
  await w.start()
  return { ...w, ...pack }
}

async function typedIn(text: string, ms: number): Promise<Win> {
  file = fakeFile(PATH, text, {}, 'm1')
  file.failSaves('DISK_FULL', 507)
  const before = await started(await openWindow(REMOTE))
  typeAtEnd(await before.opened(PATH, 'm1'), 'WORDS')
  await wait(ms)
  return before
}
const loadedAgain = async (text: string, ms: number, then: Partial<MachineView>) =>
  started(await (await typedIn(text, ms)).reload(REMOTE), then)

describe('words that cannot be handed over', () => {
  for (const [name, text, ms, then] of [
    ['its Hub cannot edit any more', 'ab', 1000, { features: ['files'] }],
    ['a long file whose machine is offline', 'x'.repeat(1024 * 1024 + 1), 400, { state: 'offline' }],
  ] as [string, string, number, Partial<MachineView>][]) {
    it(`${name}: they show in the other window once they can`, async () => {
      const one = await loadedAgain(text, ms, then)
      expect(await one.opened(PATH, 'm1')).toMatchObject({ stuck: true, state: null })
      const two = await started(await openWindow(), then)
      const packed = (await one.packTab(KEY))!
      await arrive()
      const pack = JSON.parse(JSON.stringify(packed.pack)) as TabPack
      expect(pack.edit).toBeNull()
      two.unpackTab(pack, null)
      const doc = await two.opened(PATH, 'm1')
      packed.forget()
      await wait(500)
      expect((await kept()).size).toBeGreaterThan(0)

      two.machine([box()])
      await arrive()
      await wait(1000)
      expect(doc.text()).toBe(`${text}WORDS`)
      file.failSaves(null)
      typeAtEnd(doc, '!')
      await wait(2000)
      expect(file.text).toBe(`${text}WORDS!`)
      expect([...(await kept())]).toEqual([])
    })

    it(`${name}: put back, they are this window's again`, async () => {
      const one = await loadedAgain(text, ms, then)
      await one.opened(PATH, 'm1')
      const packed = (await one.packTab(KEY))!
      await arrive()
      packed.keep()
      await arrive()
      expect([...(await kept()).keys()]).toEqual([`${one.storage()['alweice-window']} m1 ${PATH}`])
      one.machine([box()])
      await wait(1000)
      expect(one.editOf('m1', PATH)!.text()).toBe(`${text}WORDS`)
    })
  }

  it('not opened yet: they are left for the other window, too', async () => {
    const one = await (await typedIn('ab', 1000)).reload(REMOTE)
    const { packTab } = await import('../src/workspace/pack')
    one.machine([box()])
    const starting = one.start()
    const packed = (await packTab(KEY))!
    expect(packed.pack.edit).toBeNull()
    packed.forget()
    await starting
    const two = await started(await openWindow(REMOTE))
    const doc = await two.opened(PATH, 'm1')
    await wait(300)
    expect(doc.text()).toBe('abWORDS')
  })
})

it('a diff is packed as it is, and put back or taken in', async () => {
  const diff: Tab = {
    kind: 'diff',
    machine: 'local',
    root: '/w/app',
    path: 'src/new.ts',
    from: 'src/old.ts',
    group: 'committed',
  }
  const one = await started(await openWindow(PATH))
  const { insertTab, tabKey, tabs } = await import('../src/workspace/tabs')
  insertTab(diff, null)
  const packed = (await one.packTab(tabKey(diff)))!
  expect(packed.pack).toEqual({ v: 1, tab: diff })
  expect(tabs.value).toHaveLength(1)
  packed.keep()
  expect(tabs.value).toContainEqual(diff)

  const two = await started(await openWindow())
  two.unpackTab(JSON.parse(JSON.stringify(packed.pack)) as TabPack, null)
  const there = await import('../src/workspace/tabs')
  expect(there.tabs.value).toEqual([diff])
})

it('the window loaded again while its tab is out: another one finds the words', async () => {
  file = fakeFile(PATH, 'ab', {}, 'm1')
  file.failSaves('DISK_FULL', 507)
  const one = await started(await openWindow(REMOTE))
  typeAtEnd(await one.opened(PATH, 'm1'), 'WORDS')
  await one.packTab(KEY)
  await arrive()
  await started(await one.reload())
  await wait(500)
  expect((await kept()).size).toBe(1)
  const two = await started(await openWindow(REMOTE))
  const doc = await two.opened(PATH, 'm1')
  await wait(300)
  expect(doc.text()).toBe('abWORDS')
})
