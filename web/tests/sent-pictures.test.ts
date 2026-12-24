// The pictures of a message the user sent (PRD-51), over its text: which messages show them, what
// each shows until it is loaded, gone or failed, and enlarging one.
import { afterEach, describe, expect, it } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { computed } from 'vue'
import type { Item } from '../src/api'
import ConversationItem from '../src/components/conversation/ConversationItem.vue'
import { machineKey } from '../src/components/conversation/machine'
import QueuedItem from '../src/components/conversation/QueuedItem.vue'
import { answer, calls, error, useFakeCore } from './harness'

useFakeCore()

const A = `${'a'.repeat(64)}.png`
const B = `${'b'.repeat(64)}.jpg`

let shown: VueWrapper | undefined
afterEach(() => {
  shown?.unmount()
  shown = undefined
})

function item(it: Item, machine = 'local') {
  shown = mount(ConversationItem, {
    props: { item: it, live: true },
    attachTo: document.body,
    global: { provide: { [machineKey as symbol]: computed(() => machine) } },
  })
  return shown
}
const queued = (over: Record<string, unknown>) =>
  (shown = mount(QueuedItem, {
    props: { text: '', spec: null, agentName: 'my agent', ...over },
    attachTo: document.body,
  }))

const sources = (w: VueWrapper) => w.findAll('img').map((i) => i.attributes('src'))
const tile = (w: VueWrapper) => w.get('[data-test=sent-picture]')
const enlarged = (w: VueWrapper) => w.find('[data-test=picture-enlarged]')

describe('which messages show pictures', () => {
  it('a message shows them over its text, each with its number', () => {
    const w = item({ type: 'user', text: 'look', pictures: [A, B] })
    expect(sources(w)).toEqual([`/api/attachments/${A}`, `/api/attachments/${B}`])
    expect(w.findAll('img').map((i) => i.attributes('alt'))).toEqual(['Picture 1', 'Picture 2'])
    const text = w.get('[data-test=item-text]').element
    expect(tile(w).element.compareDocumentPosition(text)).toBe(Node.DOCUMENT_POSITION_FOLLOWING)
  })

  it('one with pictures only has no empty bubble', () => {
    expect(item({ type: 'user', text: '', pictures: [A] }).find('[data-test=item-text]').exists()).toBe(false)
    shown!.unmount()
    expect(queued({ pictures: [A] }).find('[data-test=item-text]').exists()).toBe(false)
  })

  it('so do a queued one, one not sent and one read while the agent worked', () => {
    let w: VueWrapper = queued({ text: 'next', pictures: [A] })
    expect(sources(w)).toEqual([`/api/attachments/${A}`])
    expect(w.get('[data-test=queued]').text()).toBe('Queued')
    w.unmount()
    w = item({ type: 'user', text: 'x', sent: false, pictures: [A] })
    expect(sources(w)).toHaveLength(1)
    expect(w.get('[data-test=not-sent]').text()).toBe('Not sent')
    w.unmount()
    expect(sources(item({ type: 'user', text: 'x', midTurn: true, pictures: [A] }))).toHaveLength(1)
  })

  it('one without pictures shows none', () => {
    expect(item({ type: 'user', text: 'x' }).find('[data-test=sent-pictures]').exists()).toBe(false)
  })

  it('those of another machine come from it', () => {
    expect(sources(item({ type: 'user', text: '', pictures: [A] }, 'm1'))).toEqual([
      `/api/machines/m1/api/attachments/${A}`,
    ])
  })
})

describe('a picture', () => {
  const one: Item = { type: 'user', text: '', pictures: [A] }

  it('has the same tile before and after it loaded', async () => {
    const w = item(one)
    const before = tile(w).classes()
    expect(tile(w).attributes('data-state')).toBe('loading')
    await w.get('img').trigger('load')
    expect(tile(w).attributes('data-state')).toBe('shown')
    expect(tile(w).classes()).toEqual(before)
  })

  it('that is gone says so, with nothing to try again', async () => {
    answer(`GET /api/attachments/${A}`, error(404, 'NOT_FOUND', 'Not found.'))
    const w = item(one)
    const before = tile(w).classes()
    await w.get('img').trigger('error')
    await flushPromises()
    expect(tile(w).text()).toBe('This picture is no longer kept.')
    expect(tile(w).classes()).toEqual(before)
    expect(w.find('button').exists()).toBe(false)
  })

  it('that failed for another reason can be tried again', async () => {
    const path = `/api/machines/m1/api/attachments/${A}`
    answer(`GET ${path}`, error(502, 'MACHINE_UNREACHABLE', 'Offline.'))
    const w = item(one, 'm1')
    await w.get('img').trigger('error')
    await flushPromises()
    expect(calls.at(-1)!.path).toBe(path)
    expect(tile(w).text()).not.toContain('no longer kept')
    await w.get('[data-test=sent-picture-retry]').trigger('click')
    // Another address: the browser asks again.
    expect(sources(w)).toEqual([`${path}?try=1`])
    await w.get('img').trigger('load')
    expect(tile(w).attributes('data-state')).toBe('shown')
  })

  it('is enlarged by a click, and closed by Escape, Close or a click beside it', async () => {
    const w = item(one)
    const button = w.get('[data-test=sent-picture] > button')
    expect(button.attributes('disabled')).toBeDefined()
    await w.get('img').trigger('load')
    for (const close of [
      () => enlarged(w).trigger('cancel'),
      () => w.get('[data-test=picture-close]').trigger('click'),
      () => w.get('[data-test=picture-around]').trigger('click'),
    ]) {
      await button.trigger('click')
      expect(enlarged(w).get('img').attributes('src')).toBe(`/api/attachments/${A}`)
      await enlarged(w).get('img').trigger('click')
      expect(enlarged(w).exists()).toBe(true)
      await close()
      await flushPromises()
      expect(enlarged(w).exists()).toBe(false)
      expect(document.activeElement).toBe(button.element)
    }
  })
})
