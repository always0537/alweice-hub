// The working folder field with the agent's recent folders under it (PRD-36), mounted on its own.
import './harness'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount, type VueWrapper } from '@vue/test-utils'
import { nextTick } from 'vue'
import FolderField from '../src/components/ui/FolderField.vue'

const FOLDERS = ['D:\\work\\repo', 'D:\\work\\alweice-hub', '/home/u/proj']

let w: VueWrapper | undefined
afterEach(() => {
  w?.unmount()
  w = undefined
  vi.restoreAllMocks()
})

function mountField(extra: Record<string, unknown> = {}) {
  const field: VueWrapper = mount(FolderField, {
    props: {
      modelValue: '',
      'onUpdate:modelValue': (v: string) => field.setProps({ modelValue: v }),
      folders: FOLDERS,
      id: 'f',
      placeholder: 'Absolute path',
      ...extra,
    },
    attachTo: document.body,
  })
  w = field
  return field
}

const input = () => w!.get('input#f')
const expanded = () => input().attributes('aria-expanded')
const options = () => w!.findAll('[role=option]')
const names = () => w!.findAll('[data-test=recent-folder-name]').map((n) => n.text())
const activeId = () => input().attributes('aria-activedescendant')
const selected = () => w!.findAll('[role=option][aria-selected=true]')

/** Sends `key` to the field as the browser does; answers the event, to read what was done. */
async function press(key: string, init: KeyboardEventInit = {}) {
  const e = new KeyboardEvent('keydown', { key, cancelable: true, bubbles: true, ...init })
  input().element.dispatchEvent(e)
  await nextTick()
  return e
}

async function type(value: string) {
  ;(input().element as HTMLInputElement).value = value
  await input().trigger('input')
}

const emitted = (name: string) => w!.emitted(name) ?? []

describe('FolderField', () => {
  it('shows the folders in two lines', async () => {
    mountField()
    const list = w!.get('[role=listbox]')
    expect(input().attributes('role')).toBe('combobox')
    expect(input().attributes('aria-autocomplete')).toBe('list')
    expect(input().attributes('aria-controls')).toBe(list.attributes('id'))
    expect(input().attributes('placeholder')).toBe('Absolute path')
    expect(list.attributes('aria-label')).toBe('Recent folders')
    expect(expanded()).toBe('false')

    await input().trigger('focus')
    expect(expanded()).toBe('true')
    expect(options()).toHaveLength(3)
    expect(names()).toEqual(['repo', 'alweice-hub', 'proj'])
    const first = options()[0]!
    expect(first.get('[data-test=recent-folder-name]').text()).toBe('repo')
    expect(first.get('[data-test=recent-folder-parent]').text()).toBe('D:\\work')
    expect(options()[2]!.get('[data-test=recent-folder-parent]').text()).toBe('/home/u')
  })

  it('opens on focus or click, never empty or read-only', async () => {
    mountField()
    await input().trigger('focus')
    expect(expanded()).toBe('true')
    await input().trigger('blur')
    expect(expanded()).toBe('false')
    await input().trigger('click')
    expect(expanded()).toBe('true')
    w!.unmount()

    mountField({ folders: [] })
    await input().trigger('focus')
    await input().trigger('click')
    await press('ArrowDown')
    expect(expanded()).toBe('false')
    expect(options()).toHaveLength(0)
    w!.unmount()

    mountField({ readonly: true, modelValue: 'D:\\work\\repo' })
    await input().trigger('focus')
    await input().trigger('click')
    await press('ArrowDown')
    expect(expanded()).toBe('false')
    w!.unmount()

    // The list comes once the field has the focus: it waits for a click or ↓.
    mountField({ folders: [] })
    await input().trigger('focus')
    await w!.setProps({ folders: FOLDERS })
    expect(expanded()).toBe('false')
    await input().trigger('click')
    expect(expanded()).toBe('true')
    await input().trigger('blur')
    await w!.setProps({ folders: [] })
    await input().trigger('focus')
    await w!.setProps({ folders: FOLDERS })
    expect(expanded()).toBe('false')
    await press('ArrowDown')
    expect(expanded()).toBe('true')
  })

  it('nothing is selected until an arrow key', async () => {
    mountField()
    await input().trigger('focus')
    expect(activeId()).toBeUndefined()
    expect(selected()).toHaveLength(0)

    const down = await press('ArrowDown')
    expect(down.defaultPrevented).toBe(true)
    expect(activeId()).toBe(options()[0]!.attributes('id'))
    expect(selected().map((o) => o.attributes('id'))).toEqual([options()[0]!.attributes('id')])
    await press('ArrowDown')
    expect(activeId()).toBe(options()[1]!.attributes('id'))
    await press('ArrowDown')
    expect(activeId()).toBe(options()[2]!.attributes('id'))
    await press('ArrowDown')
    expect(activeId()).toBe(options()[0]!.attributes('id'))
    const up = await press('ArrowUp')
    expect(up.defaultPrevented).toBe(true)
    expect(activeId()).toBe(options()[2]!.attributes('id'))

    // Closed, ↓ opens it, still with nothing selected; ↑ does nothing.
    await press('Escape')
    expect(expanded()).toBe('false')
    const upClosed = await press('ArrowUp')
    expect(upClosed.defaultPrevented).toBe(false)
    expect(expanded()).toBe('false')
    const downClosed = await press('ArrowDown')
    expect(downClosed.defaultPrevented).toBe(true)
    expect(expanded()).toBe('true')
    expect(activeId()).toBeUndefined()
    expect(selected()).toHaveLength(0)

    // Hovering an option does not select it.
    await options()[1]!.trigger('mousemove')
    await options()[1]!.trigger('mouseenter')
    expect(activeId()).toBeUndefined()
  })

  it('Enter picks the selected one or asks to list', async () => {
    mountField()
    await input().trigger('focus')
    await press('ArrowDown')
    await press('ArrowDown')
    const pickKey = await press('Enter')
    expect(pickKey.defaultPrevented).toBe(true)
    expect(emitted('update:modelValue')).toEqual([['D:\\work\\alweice-hub']])
    expect(emitted('pick')).toEqual([['D:\\work\\alweice-hub']])
    expect(emitted('enter')).toHaveLength(0)
    expect(expanded()).toBe('false')
    expect((input().element as HTMLInputElement).value).toBe('D:\\work\\alweice-hub')

    // Open, nothing selected.
    await input().trigger('click')
    expect(expanded()).toBe('true')
    const plain = await press('Enter')
    expect(plain.defaultPrevented).toBe(true)
    expect(emitted('enter')).toHaveLength(1)
    expect(emitted('pick')).toHaveLength(1)
    expect(expanded()).toBe('false')

    // Closed.
    const closed = await press('Enter')
    expect(closed.defaultPrevented).toBe(true)
    expect(emitted('enter')).toHaveLength(2)

    // Composing: nothing at all.
    await input().trigger('click')
    await press('ArrowDown')
    const composing = await press('Enter', { isComposing: true })
    expect(composing.defaultPrevented).toBe(false)
    expect(emitted('enter')).toHaveLength(2)
    expect(emitted('pick')).toHaveLength(1)
    expect(expanded()).toBe('true')
    w!.unmount()

    // Read-only: no list, Enter still asks to list.
    mountField({ readonly: true, modelValue: 'D:\\work\\repo' })
    const readOnly = await press('Enter')
    expect(readOnly.defaultPrevented).toBe(true)
    expect(emitted('enter')).toHaveLength(1)
  })

  it('Escape closes only the list', async () => {
    mountField()
    const outer = vi.fn()
    document.body.addEventListener('keydown', outer)
    try {
      await input().trigger('focus')
      const open = await press('Escape')
      expect(open.defaultPrevented).toBe(true)
      expect(outer).not.toHaveBeenCalled()
      expect(expanded()).toBe('false')
      expect(emitted('update:modelValue')).toHaveLength(0)
      expect(emitted('pick')).toHaveLength(0)
      expect(emitted('enter')).toHaveLength(0)

      const closed = await press('Escape')
      expect(closed.defaultPrevented).toBe(false)
      expect(outer).toHaveBeenCalledTimes(1)
    } finally {
      document.body.removeEventListener('keydown', outer)
    }
  })

  it('a click picks without leaving the field', async () => {
    mountField()
    await input().trigger('click')
    const e = new MouseEvent('mousedown', { cancelable: true, bubbles: true })
    options()[2]!.element.dispatchEvent(e)
    await nextTick()
    expect(e.defaultPrevented).toBe(true)
    expect(emitted('update:modelValue')).toEqual([['/home/u/proj']])
    expect(emitted('pick')).toEqual([['/home/u/proj']])
    expect(expanded()).toBe('false')
  })

  it('typing filters, case-insensitive, and closes when nothing is left', async () => {
    mountField()
    await input().trigger('focus')
    await type('WORK')
    expect(expanded()).toBe('true')
    expect(names()).toEqual(['repo', 'alweice-hub'])
    expect(emitted('input')).toHaveLength(1)
    expect(emitted('update:modelValue')).toEqual([['WORK']])

    await type('zzz')
    expect(expanded()).toBe('false')
    expect(emitted('input')).toHaveLength(2)

    await type('d:\\WORK')
    expect(expanded()).toBe('true')
    expect(names()).toEqual(['repo', 'alweice-hub'])

    await type('D:\\work\\repo')
    expect(expanded()).toBe('false')
    expect(emitted('input')).toHaveLength(4)
    expect(emitted('update:modelValue').at(-1)).toEqual(['D:\\work\\repo'])

    // Filled in from outside: all of them again.
    await type('WORK')
    await input().trigger('blur')
    await w!.setProps({ modelValue: '/home/u/proj' })
    await input().trigger('focus')
    expect(expanded()).toBe('true')
    expect(names()).toEqual(['repo', 'alweice-hub', 'proj'])
    await input().trigger('blur')
    await input().trigger('click')
    expect(names()).toEqual(['repo', 'alweice-hub', 'proj'])

    // Picked: all of them too.
    await type('alweice')
    expect(names()).toEqual(['alweice-hub'])
    await press('ArrowDown')
    await press('Enter')
    await input().trigger('click')
    expect(names()).toEqual(['repo', 'alweice-hub', 'proj'])
    w!.unmount()

    // Not filtering, the only folder being the value still shows.
    mountField({ modelValue: '/home/u/proj', folders: ['/home/u/proj'] })
    await input().trigger('focus')
    expect(expanded()).toBe('true')
  })

  it('closes on Tab, blur and scrolling around it; moves on resize', async () => {
    const viewport = Object.assign(new EventTarget(), { height: 800, offsetTop: 0 })
    Object.defineProperty(window, 'visualViewport', { configurable: true, value: viewport })
    try {
      mountField()
      vi.spyOn(input().element, 'getBoundingClientRect').mockReturnValue({
        top: 400,
        bottom: 436,
        left: 10,
        right: 310,
        width: 300,
        height: 36,
        x: 10,
        y: 400,
        toJSON: () => ({}),
      })
      const list = w!.get('[role=listbox]').element as HTMLElement
      const open = async () => {
        await input().trigger('click')
        expect(expanded()).toBe('true')
      }

      await open()
      await press('Tab')
      expect(expanded()).toBe('false')

      await open()
      await input().trigger('blur')
      expect(expanded()).toBe('false')

      // The box the field is in scrolls: closed; the list itself scrolling is fine.
      await open()
      list.dispatchEvent(new Event('scroll'))
      await nextTick()
      expect(expanded()).toBe('true')
      w!.element.dispatchEvent(new Event('scroll'))
      await nextTick()
      expect(expanded()).toBe('false')

      // The keyboard comes up: still open, now above the field.
      await open()
      expect(list.style.top).toBe('440px')
      expect(list.style.bottom).toBe('')
      const before = list.getAttribute('style')
      viewport.height = 300
      viewport.dispatchEvent(new Event('resize'))
      await nextTick()
      expect(expanded()).toBe('true')
      expect(list.getAttribute('style')).not.toBe(before)
      expect(list.style.top).toBe('')
      expect(list.style.bottom).toBe(`${window.innerHeight - 400 + 4}px`)

      viewport.height = 800
      window.dispatchEvent(new Event('resize'))
      await nextTick()
      expect(expanded()).toBe('true')
      expect(list.style.top).toBe('440px')
    } finally {
      delete (window as { visualViewport?: unknown }).visualViewport
    }
  })
})
