// Files named in a message (PRD-70): the lines the agent gets, telling them from what was typed
// again, and how a message sent or queued shows them.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, type VueWrapper } from '@vue/test-utils'
import { computed } from 'vue'
import type { Item, Mail } from '../src/api'
import ConversationItem from '../src/components/conversation/ConversationItem.vue'
import { machineKey } from '../src/components/conversation/machine'
import QueuedItem from '../src/components/conversation/QueuedItem.vue'
import { splitFiles, withFiles } from '../src/messageFiles'
import { partKey } from '../src/workspace/partContext'
import { openFile } from '../src/workspace/tabs'

vi.mock('../src/workspace/tabs', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/workspace/tabs')>()),
  openFile: vi.fn(),
}))

beforeEach(() => vi.mocked(openFile).mockClear())
let shown: VueWrapper | undefined
afterEach(() => {
  shown?.unmount()
  shown = undefined
})

const WINDOWS = 'C:\\app\\log [v2].txt'
const UNC = '\\\\nas\\share\\a b.log'
const LINUX = '/srv/it] is.log'

describe('the lines of the files (V1)', () => {
  it('come after what was typed, as the agents were tried with', () => {
    expect(withFiles('Why does it fail?', [WINDOWS, 'C:\\app\\app.log'])).toBe(
      'Why does it fail?\n\n[File: C:\\app\\log [v2].txt]\n[File: C:\\app\\app.log]',
    )
    expect(withFiles('', [LINUX])).toBe('[File: /srv/it] is.log]')
    expect(withFiles('hi', [])).toBe('hi')
  })

  it.each([
    '',
    'hi',
    'two\nlines',
    'ends with lines\n\n',
    '[File: /my/own.txt]',
    'before\n[File: /my/own.txt]\nafter',
    '[File: /my/own.txt]\n',
  ])('come back the same after %j', (typed) => {
    for (const paths of [[WINDOWS], [UNC, LINUX], [LINUX, WINDOWS, UNC, 'D:/x']]) {
      expect(splitFiles(withFiles(typed, paths))).toEqual({ typed, paths })
    }
  })

  it.each([
    'hi',
    '',
    '[File: /a.txt]\nmore',
    '[File: /a.txt] more',
    'see [File: /a.txt]',
    '[File: a.txt]',
    '[File: ../a.txt]',
    '[File: C:a.txt]',
    '[File: /a.txt',
    '[file: /a.txt]',
  ])('a text without any stays: %j', (text) => {
    expect(splitFiles(text)).toEqual({ typed: text, paths: [] })
  })
})

const provide = {
  [machineKey as symbol]: computed(() => 'm1'),
  [partKey as symbol]: computed(() => 'P2'),
}
const item = (over: Partial<Extract<Item, { type: 'user' }>>) =>
  (shown = mount(ConversationItem, {
    props: { item: { type: 'user', text: '', ...over }, live: true },
    global: { provide },
  }))
const queued = (over: Record<string, unknown>) =>
  (shown = mount(QueuedItem, {
    props: { text: '', spec: null, agentName: 'my agent', ...over },
    global: { provide },
  }))
const names = (w: VueWrapper) => w.findAll('[data-test=message-file]').map((f) => f.text())
const bubble = (w: VueWrapper) => w.find('[data-test=item-text]')

describe.each([
  ['sent', item],
  ['queued', queued],
])('a message %s (V3)', (_, show) => {
  it('shows the names, and opens the file of its machine', async () => {
    const w = show({ text: withFiles('Why?', [WINDOWS, LINUX]) })
    expect(names(w)).toEqual(['log [v2].txt', 'it] is.log'])
    expect(bubble(w).text()).toBe('Why?')
    expect(w.text()).not.toContain('app')
    const links = w.findAll('[data-test=message-file]')
    expect(links[0]!.attributes('data-tip')).toBe(WINDOWS)
    await links[1]!.trigger('click')
    expect(vi.mocked(openFile).mock.calls).toEqual([['m1', LINUX, undefined, 'P2']])
  })

  it('has no empty bubble with files only', () => {
    const w = show({ text: withFiles('', [UNC]) })
    expect(names(w)).toEqual(['a b.log'])
    expect(bubble(w).exists()).toBe(false)
  })

  it('of another session stays as it came', () => {
    const text = withFiles('Look', [LINUX])
    const mail: Mail = { from: { session: 'S2', title: 't', agent: 'a', machine: 'B' }, text }
    const w = show({ text, mail })
    expect(names(w)).toEqual([])
    expect(bubble(w).text()).toBe(text)
  })
})
