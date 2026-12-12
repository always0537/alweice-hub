// The composer, mounted on its own: when its model and mode menus show, and what they offer.
import './harness'
import { afterEach, describe, expect, it } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import Composer from '../src/components/conversation/Composer.vue'

let composer: VueWrapper | undefined
afterEach(() => {
  composer?.unmount()
  composer = undefined
})

const MODELS = [
  { id: 'm1', name: 'Small' },
  { id: 'm2', name: 'Big' },
]
const MODES = [
  { id: 'default', name: 'Ask' },
  { id: 'plan', name: 'Plan' },
]

function mountComposer(over: Record<string, unknown> = {}) {
  composer = mount(Composer, {
    props: {
      modelValue: '',
      turnRunning: false,
      canSend: true,
      stopping: false,
      models: MODELS,
      model: 'm1',
      modes: MODES,
      mode: 'default',
      sendError: '',
      stopError: '',
      switchError: '',
      compactBusy: false,
      sending: false,
      ...over,
    },
    attachTo: document.body,
  })
  return composer
}

const shows = (menu: 'model-menu' | 'mode-menu') =>
  composer!.find(`[data-test=${menu}]`).exists()

/** The option texts of a menu, opened with the keyboard and closed again. */
async function optionsOf(id: string) {
  await composer!.find(`#${id}`).trigger('keydown', { key: 'ArrowDown' })
  await flushPromises()
  const options = composer!.findAll(`#${id}-list [role=option]`).map((o) => o.text())
  await composer!.find(`#${id}-list`).trigger('keydown', { key: 'Escape' })
  await flushPromises()
  return options
}

describe('composer menus', () => {
  it('composer shows the menus once model and mode are known', async () => {
    mountComposer()
    expect(shows('model-menu')).toBe(true)
    expect(shows('mode-menu')).toBe(true)
    expect(composer!.find('#session-model').text()).toContain('Small')
    expect(composer!.find('#session-mode').text()).toContain('Ask')
    expect(await optionsOf('session-model')).toEqual(['Small', 'Big'])
    expect(await optionsOf('session-mode')).toEqual(['Ask', 'Plan'])
  })

  it('composer hides a menu while its current value is unknown', async () => {
    // The list is there but nothing says what is in use: no guess.
    mountComposer({ model: null, mode: null })
    expect(shows('model-menu')).toBe(false)
    expect(shows('mode-menu')).toBe(false)

    await composer!.setProps({ model: undefined, mode: '' })
    expect(shows('model-menu')).toBe(false)
    expect(shows('mode-menu')).toBe(false)

    // Each shows as soon as its own value is known.
    await composer!.setProps({ model: 'm2' })
    expect(shows('model-menu')).toBe(true)
    expect(shows('mode-menu')).toBe(false)
    expect(composer!.find('#session-model').text()).toContain('Big')
    await composer!.setProps({ mode: 'plan' })
    expect(shows('mode-menu')).toBe(true)
  })

  it('composer hides a menu without a list', async () => {
    mountComposer({ models: null, modes: [] })
    expect(shows('model-menu')).toBe(false)
    expect(shows('mode-menu')).toBe(false)
    await composer!.setProps({ models: undefined })
    expect(shows('model-menu')).toBe(false)
    await composer!.setProps({ models: MODELS, modes: MODES })
    expect(shows('model-menu')).toBe(true)
    expect(shows('mode-menu')).toBe(true)
  })

  it('composer adds a current value the list lacks, by its id', async () => {
    mountComposer({ model: 'claude-x-1', mode: 'bypass' })
    expect(composer!.find('#session-model').text()).toContain('claude-x-1')
    expect(await optionsOf('session-model')).toEqual(['claude-x-1', 'Small', 'Big'])
    expect(composer!.find('#session-mode').text()).toContain('bypass')
    expect(await optionsOf('session-mode')).toEqual(['bypass', 'Ask', 'Plan'])

    // Picking a listed one is passed on.
    await composer!.find('#session-model').trigger('keydown', { key: 'ArrowDown' })
    await flushPromises()
    await composer!.findAll('#session-model-list [role=option]')[2]!.trigger('mousedown')
    await flushPromises()
    expect(composer!.emitted('pickModel')).toEqual([['m2']])
  })
})

describe('composer context meter', () => {
  const USAGE = { used: 46210, size: 200000 }
  const meter = () => composer!.find('[data-test=context-meter]')

  /** True when the meter and the button are siblings in one group, the meter first. */
  function meterBefore(button: 'send' | 'stop') {
    const el = meter().element
    const other = composer!.find(`[data-test=${button}]`).element
    const group = el.parentElement!
    return (
      group === other.parentElement &&
      group.firstElementChild === el &&
      !!(el.compareDocumentPosition(other) & Node.DOCUMENT_POSITION_FOLLOWING)
    )
  }

  it('the meter sits left of send', async () => {
    mountComposer({ usage: USAGE })
    expect(meter().exists()).toBe(true)
    expect(meterBefore('send')).toBe(true)

    await composer!.setProps({ turnRunning: true })
    expect(meterBefore('stop')).toBe(true)

    await composer!.setProps({ usage: null })
    expect(meter().exists()).toBe(false)
    composer!.unmount()

    mountComposer()
    expect(meter().exists()).toBe(false)
  })
})

describe('composer compact button', () => {
  const USAGE = { used: 46210, size: 200000 }
  const compact = () => composer!.find('[data-test=compact]')
  /** Where each of these is among the children of the compact button's group (-1: not there). */
  const places = (...names: string[]) => {
    const children = [...compact().element.parentElement!.children]
    return names.map((n) => children.findIndex((c) => c.getAttribute('data-test') === n))
  }

  it('the compact button sits between ctx and send', async () => {
    mountComposer({ usage: USAGE })
    const [meterAt, compactAt, sendAt] = places('context-meter', 'compact', 'send')
    expect(meterAt).toBeGreaterThanOrEqual(0)
    expect(compactAt).toBe(meterAt! + 1)
    expect(sendAt).toBeGreaterThan(compactAt!)
    expect(compact().attributes('aria-label')).toBe('Compact conversation')
    expect(compact().attributes('data-tip')).toBe('Compact conversation')
    expect(compact().attributes('disabled')).toBeUndefined()

    await composer!.setProps({ turnRunning: true })
    const [compactNow, stopAt] = places('compact', 'stop')
    expect(stopAt).toBeGreaterThan(compactNow!)

    // Without a meter it is there all the same.
    await composer!.setProps({ usage: null, turnRunning: false })
    expect(places('context-meter', 'compact')).toEqual([-1, 0])
  })

  it('the compact button sits between ctx and send: when it can be pressed', async () => {
    // Nothing typed (Send cannot be pressed): it can.
    mountComposer({ canSend: false, modelValue: '' })
    expect(compact().attributes('disabled')).toBeUndefined()
    await compact().trigger('click')
    expect(composer!.emitted('compact')).toEqual([[]])
    expect(composer!.emitted('send')).toBeUndefined()

    await composer!.setProps({ compactBusy: true })
    expect(compact().attributes('disabled')).toBeDefined()
    expect(compact().attributes('data-tip')).toBe('A compaction is already queued or running')
    expect(compact().attributes('aria-label')).toBe('Compact conversation')

    await composer!.setProps({ compactBusy: false, sending: true })
    expect(compact().attributes('disabled')).toBeDefined()
    expect(compact().attributes('data-tip')).toBe('Compact conversation')
  })
})
