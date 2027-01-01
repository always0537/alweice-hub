import { answer, calls, error, later, sessionOf, useFakeCore } from './harness'
import { afterEach, describe, expect, it } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import type { Session } from '../src/api'
import ContextMeter from '../src/components/conversation/ContextMeter.vue'

useFakeCore()

const PARTS = 'GET /api/sessions/S1/context'
const DEFAULT = 'GET /api/auto-compact'
const SAVE = 'PUT /api/sessions/S1/auto-compact'
const ok = (body: unknown) => ({ status: 200, body })

let meter: VueWrapper | undefined
afterEach(() => {
  meter?.unmount()
  meter = undefined
})

const running = (over: Partial<Session> = {}) => sessionOf('S1', { state: 'running', ...over })
const pill = () => meter!.get<HTMLButtonElement>('[data-test=context-meter]')
const shown = (test: string) => [...document.querySelectorAll<HTMLElement>(`[data-test=${test}]`)]
const textOf = (test: string) => shown(test).map((el) => el.textContent!.trim())
const isOpen = () => pill().attributes('aria-expanded') === 'true'

async function press() {
  await pill().trigger('click')
  await flushPromises()
}

async function openPanel(over: Partial<Session> = {}) {
  const props = { usage: { used: 398000, size: 1000000 }, session: running(over) }
  meter = mount(ContextMeter, { props, attachTo: document.body })
  await press()
}

const choice = () => document.querySelector<HTMLButtonElement>('[data-test=auto-compact] button')!
const optionsShown = () =>
  [...document.querySelectorAll<HTMLElement>('[data-test=context-panel] [role=option]')]
const labels = () => optionsShown().map((o) => o.textContent!.trim())

async function choose(label: string) {
  choice().click()
  await flushPromises()
  const option = optionsShown().find((o) => o.textContent!.trim() === label)!
  option.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true }))
  await flushPromises()
}

const sent = () =>
  calls.filter((c) => `${c.method} ${c.path}` === SAVE).map((c) => JSON.parse(c.body!).threshold)

describe('what fills the context', () => {
  it('shows the parts, each as long as its share of what is used', async () => {
    const parts = [
      { name: 'Messages', tokens: 300000 },
      { name: 'System tools', tokens: 100000 },
    ]
    answer(PARTS, ok({ context: { used: 400000, size: 1000000, parts } }))
    await openPanel()
    expect(textOf('context-total')).toEqual(['400k of 1M tokens · 40%'])
    expect(textOf('context-part')).toEqual(['Messages300k', 'System tools100k'])
    expect(shown('context-bar').map((bar) => bar.style.width)).toEqual(['75%', '25%'])
  })

  it('says so while it reads, and when there are none', async () => {
    const reply = later()
    answer(PARTS, reply.reply)
    await openPanel({ agentName: 'Codex' })
    expect(textOf('context-total')).toEqual(['398k of 1M tokens · 39%'])
    expect(textOf('context-note')).toEqual(['Loading…'])
    reply.give(ok({ context: null }))
    await flushPromises()
    expect(textOf('context-note')).toEqual(["Codex doesn't say what fills its context."])
  })

  it('reads again when it is opened again', async () => {
    answer(PARTS, error(424, 'AGENT_ERROR', 'no'), ok({ context: null }))
    await openPanel()
    expect(textOf('context-note')).toEqual(["Couldn't read what fills the context."])
    await press()
    expect(isOpen()).toBe(false)
    await press()
    expect(textOf('context-note')).toEqual(["work doesn't say what fills its context."])
  })

  it('closes with Escape, which gives the focus back, and with a press outside', async () => {
    answer(PARTS, ok({ context: null }))
    await openPanel()
    const [panel] = shown('context-panel')
    panel!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await flushPromises()
    expect(isOpen()).toBe(false)
    expect(document.activeElement).toBe(pill().element)
    await press()
    expect(isOpen()).toBe(true)
    document.body.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }))
    await flushPromises()
    expect(isOpen()).toBe(false)
  })

  it('of an older Hub is only the total', async () => {
    calls.length = 0
    await openPanel({ autoCompact: undefined })
    expect(textOf('context-total')).toEqual(['398k of 1M tokens · 39%'])
    expect(shown('context-note')).toEqual([])
    expect(choice()).toBeNull()
    expect(calls).toEqual([])
  })
})

describe('auto compact of a conversation', () => {
  it('follows the default, or has its own', async () => {
    answer(PARTS, ok({ context: null }))
    answer(SAVE, ok(running()))
    await openPanel()
    expect(choice().textContent).toContain('Default (80%)')
    await choose('70%')
    expect(choice().textContent).toContain('70%')
    await meter!.setProps({ session: running({ autoCompact: 70 }) })
    await choose('Off')
    await meter!.setProps({ session: running({ autoCompact: 0 }) })
    expect(choice().textContent).toContain('Off')
    await choose('Default (80%)')
    await meter!.setProps({ session: running() })
    expect(choice().textContent).toContain('Default (80%)')
    expect(sent()).toEqual([70, 0, null])
  })

  it('offers each fifth percent and the one it has', async () => {
    answer(PARTS, ok({ context: null }))
    answer(DEFAULT, ok({ threshold: 0 }))
    await openPanel({ autoCompact: 72 })
    choice().click()
    await flushPromises()
    const offered = labels()
    expect(offered.slice(0, 4)).toEqual(['Default (Off)', 'Off', '20%', '25%'])
    expect(offered.slice(-6)).toEqual(['70%', '72%', '75%', '80%', '85%', '90%'])
  })

  it('does without the default when it cannot be read', async () => {
    answer(PARTS, ok({ context: null }))
    answer(DEFAULT, error(409, 'X', 'no'))
    await openPanel()
    expect(choice().textContent!.trim()).toBe('Default')
  })

  it('goes back and says why when it is not saved', async () => {
    answer(PARTS, ok({ context: null }))
    answer(SAVE, error(409, 'STARTED_ELSEWHERE', 'This session was started by another Hub.'))
    await openPanel({ autoCompact: 50 })
    await choose('70%')
    expect(choice().textContent).toContain('50%')
    expect(textOf('auto-compact-error')).toEqual(['This session was started by another Hub.'])
  })
})
