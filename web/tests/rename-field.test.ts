import { setTouchPrimary } from './harness'
import { afterEach, describe, expect, it } from 'vitest'
import { mount, type VueWrapper } from '@vue/test-utils'
import RenameField from '../src/components/ui/RenameField.vue'

const FAMILY = String.fromCodePoint(0x1f468, 0x200d, 0x1f469, 0x200d, 0x1f467)

let w: VueWrapper | undefined
afterEach(() => {
  w?.unmount()
  w = undefined
  setTouchPrimary(false)
})

function mountField(value: string, busy = false) {
  w = mount(RenameField, {
    props: { value, placeholder: 'New conversation', busy },
    attachTo: document.body,
  })
  return w
}

const input = () => w!.get('[data-test=rename-input]').element as HTMLInputElement
const saves = () => (w!.emitted('save') ?? []).map((a) => a[0])
const cancels = () => (w!.emitted('cancel') ?? []).length

async function type(text: string) {
  const el = input()
  el.setRangeText(text, el.selectionStart!, el.selectionEnd!, 'end')
  await w!.get('[data-test=rename-input]').trigger('input')
}

async function paste(text: string) {
  const e = new Event('paste', { cancelable: true })
  Object.defineProperty(e, 'clipboardData', { value: { getData: () => text } })
  input().dispatchEvent(e)
  await w!.vm.$nextTick()
  return e
}

async function enter(init: KeyboardEventInit = {}) {
  const e = new KeyboardEvent('keydown', { key: 'Enter', cancelable: true, ...init })
  input().dispatchEvent(e)
  await w!.vm.$nextTick()
  return e
}

describe('rename field', () => {
  it('prefills, focuses and selects', () => {
    const long = '中'.repeat(250)
    for (const value of ['  Fix bug ', long]) {
      mountField(value)
      expect(input().value).toBe(value)
      expect(document.activeElement).toBe(input())
      expect(input().selectionStart).toBe(0)
      expect(input().selectionEnd).toBe(value.length)
      expect(input().placeholder).toBe('New conversation')
      expect(input().getAttribute('aria-label')).toBe('Name')
      expect(input().type).toBe('text')
      expect(input().hasAttribute('maxlength')).toBe(false)
      w!.unmount()
      w = undefined
    }
  })

  it('saves on Enter, not while composing', async () => {
    mountField('Fix bug')
    await type('  New name ')
    await enter({ isComposing: true })
    expect(saves()).toEqual([])
    expect(cancels()).toBe(0)
    const e = await enter()
    expect(saves()).toEqual(['New name'])
    expect(cancels()).toBe(0)
    expect(e.defaultPrevented).toBe(true)
    await enter()
    expect(saves()).toEqual(['New name'])
  })

  it('cancels on Enter when nothing changed', async () => {
    mountField('Fix bug ')
    await enter()
    expect(cancels()).toBe(1)
    expect(saves()).toEqual([])
    w!.unmount()

    mountField('Fix bug ')
    await type('Fix bug')
    await enter()
    expect(cancels()).toBe(1)
    expect(saves()).toEqual([])
    w!.unmount()

    for (const typed of ['', ' \t ']) {
      mountField('Fix bug')
      await type(typed)
      await enter()
      expect(cancels()).toBe(1)
      expect(saves()).toEqual([])
      w!.unmount()
    }
    w = undefined
  })

  it('cancels on Escape and blur', async () => {
    mountField('Fix bug')
    const esc = new KeyboardEvent('keydown', { key: 'Escape', cancelable: true, bubbles: true })
    let outside = 0
    document.body.addEventListener('keydown', () => outside++, { once: true })
    input().dispatchEvent(esc)
    expect(cancels()).toBe(1)
    expect(esc.defaultPrevented).toBe(true)
    expect(outside).toBe(0)
    w!.unmount()

    mountField('Fix bug')
    input().blur()
    expect(cancels()).toBe(1)
    w!.unmount()

    mountField('Fix bug', true)
    input().blur()
    expect(cancels()).toBe(0)
    w!.unmount()

    mountField('Fix bug')
    await type('Other')
    await enter()
    expect(saves()).toEqual(['Other'])
    input().blur()
    expect(cancels()).toBe(0)
    await w!.setProps({ busy: true })
    input().blur()
    expect(cancels()).toBe(0)
    await w!.setProps({ busy: false })
    input().focus()
    input().blur()
    expect(cancels()).toBe(1)
  })

  it('cleans what is typed or pasted', async () => {
    mountField('ab')
    input().setSelectionRange(1, 1)
    const e = await paste('a\r\nb\tc')
    expect(e.defaultPrevented).toBe(true)
    expect(input().value).toBe('aa b cb')
    expect(input().selectionStart).toBe(6)
    expect(input().selectionEnd).toBe(6)

    input().setSelectionRange(1, 1)
    await type('\u0007')
    expect(input().value).toBe('a a b cb')
    expect(input().selectionStart).toBe(2)
    w!.unmount()

    mountField('中'.repeat(199))
    input().setSelectionRange(199, 199)
    await type('ab')
    expect(input().value).toBe('中'.repeat(199) + 'a')
    expect(input().selectionStart).toBe(200)
    w!.unmount()

    mountField('a'.repeat(198))
    input().setSelectionRange(198, 198)
    await paste('b' + FAMILY + FAMILY)
    expect(input().value).toBe('a'.repeat(198) + 'b' + FAMILY)
    expect(input().selectionStart).toBe(input().value.length)
    w!.unmount()

    mountField('中'.repeat(250))
    expect(input().value).toBe('中'.repeat(250))
    input().setSelectionRange(250, 250)
    await type('x')
    expect(input().value).toBe('中'.repeat(200))
  })

  it('saves with a button on touch, without losing the focus first', async () => {
    const button = () => w!.find('[data-test=rename-save]')

    mountField('Fix bug')
    expect(button().exists()).toBe(false)
    w!.unmount()

    setTouchPrimary(true)
    mountField('Fix bug')
    expect(input().getAttribute('enterkeyhint')).toBe('done')
    expect(button().attributes('aria-label')).toBe('Save')
    await type('  New name ')
    const down = new MouseEvent('mousedown', { cancelable: true, bubbles: true })
    button().element.dispatchEvent(down)
    expect(down.defaultPrevented).toBe(true)
    await button().trigger('click')
    expect(saves()).toEqual(['New name'])
    expect(cancels()).toBe(0)
    w!.unmount()

    mountField('Fix bug')
    await button().trigger('click')
    expect(saves()).toEqual([])
    expect(cancels()).toBe(1)
  })

  it('disabled while busy', async () => {
    mountField('Fix bug', true)
    expect(input().disabled).toBe(true)
    await w!.setProps({ busy: false })
    expect(input().disabled).toBe(false)
  })
})
