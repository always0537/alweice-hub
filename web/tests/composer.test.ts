// The composer, mounted on its own: when its model and mode menus show, and what they offer.
import { COMPACT, RESUME, setTouchPrimary } from './harness'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import Composer from '../src/components/conversation/Composer.vue'
import type { EarlierList } from '../src/earlier'

let composer: VueWrapper | undefined
afterEach(() => {
  composer?.unmount()
  composer = undefined
  // This file does not use useFakeCore, which would set it back.
  setTouchPrimary(false)
})

const MODELS = [
  { id: 'm1', name: 'Small' },
  { id: 'm2', name: 'Big' },
]
const MODES = [
  { id: 'default', name: 'Ask' },
  { id: 'plan', name: 'Plan' },
]

const EFFORTS = [
  { id: 'low', name: 'Low' },
  { id: 'high', name: 'High' },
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
      commands: [COMPACT],
      ...over,
    },
    attachTo: document.body,
  })
  return composer
}

const shows = (menu: 'model-menu' | 'effort-menu' | 'mode-menu') =>
  composer!.find(`[data-test=${menu}]`).exists()

/** The option texts of a menu, opened with the keyboard and closed again. */
async function optionsOf(id: string) {
  await composer!.find(`[id$=${id}]`).trigger('keydown', { key: 'ArrowDown' })
  await flushPromises()
  const options = composer!.findAll(`[id$=${id}-list] [role=option]`).map((o) => o.text())
  await composer!.find(`[id$=${id}-list]`).trigger('keydown', { key: 'Escape' })
  await flushPromises()
  return options
}

describe('composer menus', () => {
  it('composer shows the menus once model and mode are known', async () => {
    mountComposer()
    expect(shows('model-menu')).toBe(true)
    expect(shows('mode-menu')).toBe(true)
    expect(composer!.find('[id$=session-model]').text()).toContain('Small')
    expect(composer!.find('[id$=session-mode]').text()).toContain('Ask')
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
    expect(composer!.find('[id$=session-model]').text()).toContain('Big')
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

  it('composer shows the effort between the model and the mode, and passes on a pick', async () => {
    mountComposer({ efforts: EFFORTS, effort: 'low' })
    const menus = composer!.findAll('[data-test$=-menu]').map((m) => m.attributes('data-test'))
    expect(menus).toEqual(['model-menu', 'effort-menu', 'mode-menu'])
    const menu = composer!.find('[id$=session-effort]')
    expect(menu.text()).toBe('Low')
    const label = composer!.find('[id$=session-effort-label]')
    expect(label.text()).toBe('Effort')
    expect(menu.attributes('aria-labelledby')).toContain(label.attributes('id'))
    expect(await optionsOf('session-effort')).toEqual(['Low', 'High'])

    await menu.trigger('keydown', { key: 'ArrowDown' })
    await flushPromises()
    await composer!.findAll('[id$=session-effort-list] [role=option]')[1]!.trigger('mousedown')
    await flushPromises()
    expect(composer!.emitted('pickEffort')).toEqual([['high']])
  })

  it.each<[string, Record<string, unknown>]>([
    ['the model has none', { efforts: [], effort: null }],
    ['the one in use is not known', { efforts: EFFORTS, effort: null }],
    ['an older core does not tell', {}],
  ])('composer has no effort menu when %s', (_, over) => {
    mountComposer(over)
    expect(shows('model-menu')).toBe(true)
    expect(shows('effort-menu')).toBe(false)
  })

  it('composer adds a current value the list lacks, by its id', async () => {
    mountComposer({ model: 'claude-x-1', mode: 'bypass' })
    expect(composer!.find('[id$=session-model]').text()).toContain('claude-x-1')
    expect(await optionsOf('session-model')).toEqual(['claude-x-1', 'Small', 'Big'])
    expect(composer!.find('[id$=session-mode]').text()).toContain('bypass')
    expect(await optionsOf('session-mode')).toEqual(['bypass', 'Ask', 'Plan'])

    // Picking a listed one is passed on.
    await composer!.find('[id$=session-model]').trigger('keydown', { key: 'ArrowDown' })
    await flushPromises()
    await composer!.findAll('[id$=session-model-list] [role=option]')[2]!.trigger('mousedown')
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

describe('composer command list', () => {
  const field = () => composer!.find('[data-test=chat-input]')
  const area = () => field().element as HTMLTextAreaElement
  const menu = () => composer!.find('[data-test=slash-menu]')
  const options = () => composer!.findAll('[data-test=slash-option]')

  /** Mounted with the text kept in step, as `v-model` keeps it in the view. */
  function mountTyping(over: Record<string, unknown> = {}) {
    const w = mountComposer({
      'onUpdate:modelValue': (v: string) => w.setProps({ modelValue: v }),
      ...over,
    })
    return w
  }

  /** Types `text` with the caret at `at` (the end unless given). */
  async function type(text: string, at = text.length) {
    area().value = text
    area().setSelectionRange(at, at)
    await field().trigger('input')
    await flushPromises()
  }

  async function key(name: string, init: Record<string, unknown> = {}) {
    await field().trigger('keydown', { key: name, ...init })
    await flushPromises()
  }

  it('slash shows the command list', async () => {
    mountTyping()
    expect(field().attributes('role')).toBe('combobox')
    expect(field().attributes('aria-expanded')).toBe('false')

    await type('/')
    expect(menu().exists()).toBe(true)
    expect(menu().attributes('role')).toBe('listbox')
    expect(field().attributes('aria-controls')).toBe(menu().attributes('id'))
    expect(field().attributes('aria-expanded')).toBe('true')
    expect(options()).toHaveLength(1)
    expect(options()[0]!.attributes('role')).toBe('option')
    expect(options()[0]!.attributes('data-name')).toBe('compact')
    const [usage, description] = options()[0]!.findAll('span').map((s) => s.text())
    expect(usage).toBe('/compact [instructions]')
    expect(description).toBe('Summarize the conversation to free up context')

    await type('/c')
    expect(options()).toHaveLength(1)
    // The same case only.
    await type('/C')
    expect(menu().exists()).toBe(false)
    await type('/x')
    expect(menu().exists()).toBe(false)
    expect(field().attributes('aria-expanded')).toBe('false')

    // The caret past the first space: closed; back on the name: open.
    await type('/compact keep')
    expect(menu().exists()).toBe(false)
    area().setSelectionRange(3, 3)
    await field().trigger('keyup', { key: 'ArrowLeft' })
    expect(menu().exists()).toBe(true)
    await type('/compact keep')
    expect(menu().exists()).toBe(false)

    // Only at the very start.
    await type('a /b')
    expect(menu().exists()).toBe(false)
    await type(' /')
    expect(menu().exists()).toBe(false)

    // Escape closes it until the text changes.
    await type('/')
    await key('Escape')
    expect(menu().exists()).toBe(false)
    await field().trigger('keyup', { key: 'Escape' })
    expect(menu().exists()).toBe(false)
    await type('/c')
    expect(menu().exists()).toBe(true)

    // The `/` deleted: closed.
    await type('')
    expect(menu().exists()).toBe(false)
  })

  it('slash shows the command list: picking one', async () => {
    mountTyping()
    // Nothing selected: Enter sends what is typed.
    await type('/')
    await key('Enter')
    expect(composer!.emitted('send')).toHaveLength(1)

    await key('ArrowDown')
    const option = options()[0]!
    expect(option.attributes('aria-selected')).toBe('true')
    expect(option.attributes('id')).toBeTruthy()
    expect(field().attributes('aria-activedescendant')).toBe(option.attributes('id'))
    await key('Enter')
    expect(area().value).toBe('/compact ')
    expect(area().selectionStart).toBe(9)
    expect(menu().exists()).toBe(false)
    expect(field().attributes('aria-activedescendant')).toBeUndefined()
    expect(composer!.emitted('send')).toHaveLength(1)

    // Tab picks the selected one too.
    await type('/c')
    await key('ArrowDown')
    await key('Tab')
    expect(area().value).toBe('/compact ')
    expect(menu().exists()).toBe(false)

    // A click picks it and leaves the focus in the field.
    area().focus()
    await type('/')
    await options()[0]!.trigger('mousedown')
    await flushPromises()
    expect(area().value).toBe('/compact ')
    expect(area().selectionStart).toBe(9)
    expect(menu().exists()).toBe(false)
    expect(document.activeElement).toBe(area())
    expect(composer!.emitted('send')).toHaveLength(1)
  })

  it('slash shows the command list: the arrow keys go round', async () => {
    const plan = { ...COMPACT, name: 'plan', args: '', description: 'Plan' }
    mountTyping({ commands: [COMPACT, plan] })
    await type('/')
    const selected = () => options().map((o) => o.attributes('aria-selected'))
    expect(selected()).toEqual(['false', 'false'])
    await key('ArrowUp')
    expect(selected()).toEqual(['false', 'true'])
    await key('ArrowDown')
    expect(selected()).toEqual(['true', 'false'])
    await key('ArrowUp')
    expect(selected()).toEqual(['false', 'true'])
    expect(options()[1]!.findAll('span')[0]!.text()).toBe('/plan')
    // Filtering again starts with nothing selected.
    await type('/p')
    expect(selected()).toEqual(['false'])
    // Nothing selected: Tab is left to the browser.
    const tab = new KeyboardEvent('keydown', { key: 'Tab', cancelable: true })
    area().dispatchEvent(tab)
    expect(tab.defaultPrevented).toBe(false)
  })

  it('slash shows the command list: read when it is not there yet', async () => {
    mountTyping({ commands: null })
    await type('hello')
    expect(composer!.emitted('loadCommands')).toBeUndefined()
    await type('/')
    expect(composer!.emitted('loadCommands')).toHaveLength(1)
    expect(menu().exists()).toBe(false)
    await composer!.setProps({ commands: [COMPACT] })
    expect(menu().exists()).toBe(true)
  })
})

describe('composer enter', () => {
  const field = () => composer!.find('[data-test=chat-input]')
  const area = () => field().element as HTMLTextAreaElement
  const hint = () => composer!.find('[data-test=chat-hint]')

  function mountTyping() {
    const w = mountComposer({
      'onUpdate:modelValue': (v: string) => w.setProps({ modelValue: v }),
    })
    return w
  }

  async function type(text: string) {
    area().value = text
    area().setSelectionRange(text.length, text.length)
    await field().trigger('input')
    await flushPromises()
  }

  /** Presses a key in the field; answers whether the browser was kept from its own handling. */
  async function press(key: string, init: KeyboardEventInit = {}) {
    const e = new KeyboardEvent('keydown', { key, cancelable: true, bubbles: true, ...init })
    area().dispatchEvent(e)
    await flushPromises()
    return e.defaultPrevented
  }

  const sent = () => composer!.emitted('send')?.length ?? 0

  it('enter sends on a computer', async () => {
    mountTyping()
    await type('hello')
    expect(await press('Enter')).toBe(true)
    expect(sent()).toBe(1)
    // Shift+Enter is a new line, left to the browser.
    expect(await press('Enter', { shiftKey: true })).toBe(false)
    expect(sent()).toBe(1)
  })

  it('enter makes a new line on a touch device', async () => {
    setTouchPrimary(true)
    mountTyping()
    await type('hello')
    expect(await press('Enter')).toBe(false)
    expect(sent()).toBe(0)
    // Only Send sends.
    await composer!.find('[data-test=send]').trigger('click')
    expect(sent()).toBe(1)
  })

  it('enter picks the selected command on a touch device', async () => {
    setTouchPrimary(true)
    mountTyping()
    // Nothing selected: a new line, not a send.
    await type('/')
    expect(composer!.find('[data-test=slash-menu]').exists()).toBe(true)
    expect(await press('Enter')).toBe(false)
    expect(sent()).toBe(0)
    // One selected: Enter picks it, as on a computer.
    expect(await press('ArrowDown')).toBe(true)
    expect(await press('Enter')).toBe(true)
    expect(area().value).toBe('/compact ')
    expect(sent()).toBe(0)
  })

  it('send shows beside stop while a turn runs on a touch device', async () => {
    setTouchPrimary(true)
    mountTyping()
    await composer!.setProps({ turnRunning: true })
    await type('one more thing')
    const buttons = composer!.findAll('[data-test=stop], [data-test=send]')
    expect(buttons.map((b) => b.attributes('data-test'))).toEqual(['stop', 'send'])
    // Enter is still a new line; Send queues it.
    expect(await press('Enter')).toBe(false)
    expect(sent()).toBe(0)
    await composer!.find('[data-test=send]').trigger('click')
    expect(sent()).toBe(1)
  })

  it('only stop shows while a turn runs on a computer', async () => {
    mountTyping()
    await composer!.setProps({ turnRunning: true })
    await type('one more thing')
    expect(composer!.find('[data-test=stop]').exists()).toBe(true)
    expect(composer!.find('[data-test=send]').exists()).toBe(false)
    // Enter queues it.
    expect(await press('Enter')).toBe(true)
    expect(sent()).toBe(1)
  })

  it('hides the enter hint on a touch device', async () => {
    mountComposer()
    expect(hint().text()).toBe('Enter to send, Shift + Enter for a new line')
    composer!.unmount()

    setTouchPrimary(true)
    mountComposer()
    expect(hint().exists()).toBe(false)
  })

  it('enter while composing does not send', async () => {
    for (const touch of [false, true]) {
      setTouchPrimary(touch)
      mountTyping()
      await type('にほん')
      expect(await press('Enter', { isComposing: true })).toBe(false)
      expect(sent()).toBe(0)
      composer!.unmount()
    }
  })
})

describe('composer earlier conversations', () => {
  const field = () => composer!.find('[data-test=chat-input]')
  const menu = () => composer!.find('[data-test=earlier-menu]')
  const options = () => composer!.findAll('[data-test=earlier-option]')
  const selected = () =>
    options()
      .filter((o) => o.attributes('aria-selected') === 'true')
      .map((o) => o.attributes('data-id'))
  const listOf = (ids: string[], over: Partial<EarlierList> = {}): EarlierList => ({
    rows: ids.map((id) => ({ id, title: `Title ${id}`, time: '', inSidebar: false })),
    status: null,
    busy: false,
    ...over,
  })
  const saying = (text: string) => listOf([], { status: { text, error: false } })
  const mountOpen = (earlier: EarlierList) =>
    mountComposer({ modelValue: '/resume', commands: [COMPACT, RESUME], earlier })

  /** Presses a key in the field; answers whether the browser was kept from its own handling. */
  async function press(key: string, init: KeyboardEventInit = {}) {
    const e = new KeyboardEvent('keydown', { key, cancelable: true, bubbles: true, ...init })
    field().element.dispatchEvent(e)
    await flushPromises()
    return e.defaultPrevented
  }
  const picked = () => (composer!.emitted('pickEarlier') ?? []).map(([row]) => (row as { id: string }).id)

  it('the keys go round, Enter picks, Escape closes', async () => {
    mountOpen(listOf(['a', 'b', 'c']))
    expect(menu().attributes('role')).toBe('listbox')
    expect(menu().attributes('aria-label')).toBe('Earlier conversations')
    expect(field().attributes('aria-controls')).toBe(menu().attributes('id'))
    expect(field().attributes('aria-expanded')).toBe('true')
    expect(composer!.find('[data-test=slash-menu]').exists()).toBe(false)
    expect(selected()).toEqual(['a'])
    expect(await press('ArrowUp')).toBe(true)
    expect(selected()).toEqual(['c'])
    expect(field().attributes('aria-activedescendant')).toBe(options()[2]!.attributes('id'))
    await press('ArrowDown')
    await press('ArrowDown')
    expect(selected()).toEqual(['b'])

    // Composing, and what stays the field's own.
    for (const key of ['ArrowDown', 'Enter', 'Escape']) {
      expect(await press(key, { isComposing: true })).toBe(false)
    }
    expect(await press('Tab')).toBe(false)
    expect(await press('Enter', { shiftKey: true })).toBe(false)
    expect(selected()).toEqual(['b'])
    expect(picked()).toEqual([])
    expect(composer!.emitted('closeEarlier')).toBeUndefined()

    expect(await press('Enter')).toBe(true)
    expect(picked()).toEqual(['b'])
    expect(await press('Escape')).toBe(true)
    expect(composer!.emitted('closeEarlier')).toHaveLength(1)
    expect(composer!.emitted('send')).toBeUndefined()
  })

  it('a click picks, and the focus stays in the field', async () => {
    mountOpen(listOf(['a', 'b']))
    const press = new MouseEvent('mousedown', { bubbles: true, cancelable: true })
    options()[1]!.element.dispatchEvent(press)
    expect(press.defaultPrevented).toBe(true)
    expect(picked()).toEqual(['b'])
  })

  it('the first one is selected again when the text or the rows change', async () => {
    mountOpen(listOf(['a', 'b', 'c']))
    await press('ArrowDown')
    await composer!.setProps({ modelValue: '/resume t' })
    expect(selected()).toEqual(['a'])
    await press('ArrowDown')
    await composer!.setProps({ earlier: listOf(['b', 'c']) })
    expect(selected()).toEqual(['b'])
    // Only renamed: it stays.
    await press('ArrowDown')
    const renamed = listOf(['b', 'c'])
    renamed.rows[0]!.title = 'New'
    await composer!.setProps({ earlier: renamed })
    expect(selected()).toEqual(['c'])
  })

  it('the selected one is scrolled to when that changes, not when the rows are only made anew', async () => {
    const scrolled = vi.spyOn(Element.prototype, 'scrollIntoView')
    mountOpen(listOf(['a', 'b', 'c']))
    await press('ArrowDown')
    expect(scrolled.mock.contexts).toEqual([options()[1]!.element])
    await composer!.setProps({ earlier: listOf(['a', 'b', 'c']) })
    await flushPromises()
    expect(scrolled).toHaveBeenCalledOnce()
    await composer!.setProps({ earlier: listOf(['b', 'c']) })
    await flushPromises()
    expect(scrolled).toHaveBeenCalledTimes(2)
    scrolled.mockRestore()
  })

  it('while one is opened, none can be picked', async () => {
    mountOpen(listOf(['a', 'b'], { busy: true }))
    expect(await press('Enter')).toBe(true)
    await press('ArrowDown')
    await options()[1]!.trigger('mousedown')
    expect(selected()).toEqual(['a'])
    expect(picked()).toEqual([])
    expect(composer!.emitted('send')).toBeUndefined()
  })

  it('while one is opened, the field cannot be typed in and the list stays', async () => {
    mountOpen(listOf(['a'], { busy: true }))
    const area = field().element as HTMLTextAreaElement
    expect(area.readOnly).toBe(true)
    expect(await press('Escape')).toBe(true)
    expect(composer!.emitted('closeEarlier')).toBeUndefined()
    // It could not be: another one can be picked, or something else typed.
    await composer!.setProps({ earlier: listOf(['a']) })
    expect(area.readOnly).toBe(false)
  })

  it('on a touch device Enter picks; with nothing to pick it is a new line', async () => {
    setTouchPrimary(true)
    mountOpen(saying('Looking for earlier conversations…'))
    expect(await press('Enter')).toBe(false)
    await composer!.setProps({ earlier: saying('No matching conversations.') })
    expect(await press('Enter')).toBe(false)
    await composer!.setProps({ earlier: listOf(['a']) })
    expect(await press('Enter')).toBe(true)
    expect(picked()).toEqual(['a'])
    expect(composer!.emitted('send')).toBeUndefined()
  })
})
