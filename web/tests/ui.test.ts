import './harness'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { nextTick } from 'vue'
import AgentLogo from '../src/components/ui/AgentLogo.vue'
import Btn from '../src/components/ui/Btn.vue'
import CopyBtn from '../src/components/ui/CopyBtn.vue'
import Icon from '../src/components/ui/Icon.vue'
import Modal from '../src/components/ui/Modal.vue'
import Select from '../src/components/ui/Select.vue'
import ServiceLogo from '../src/components/ui/ServiceLogo.vue'
import Tooltip from '../src/components/ui/Tooltip.vue'
import { agentLogos } from '../src/components/ui/agentLogos'
import { iconPaths } from '../src/components/ui/icons'
import { serviceLogos } from '../src/components/ui/serviceLogos'
import { closeDialog, openProjectPlugins, ui } from '../src/ui'

/** The DOM serializes `<path/>` as `<path></path>`. */
function svgHtml(paths: string) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg')
  svg.innerHTML = paths
  return svg.innerHTML
}

const mounted: VueWrapper[] = []
function track<T extends VueWrapper>(w: T): T {
  mounted.push(w)
  return w
}

function clipboard(write?: (text: string) => Promise<void>) {
  Object.defineProperty(navigator, 'clipboard', {
    value: write && { writeText: vi.fn(write) },
    configurable: true,
  })
  return navigator.clipboard as unknown as { writeText: ReturnType<typeof vi.fn> } | undefined
}

afterEach(() => {
  for (const w of mounted.splice(0)) w.unmount()
  document.body.innerHTML = ''
  vi.useRealTimers()
  clipboard(undefined)
})

describe('Modal', () => {
  it('modal opens, closes and gives focus back', async () => {
    const opener = document.createElement('button')
    document.body.append(opener)
    opener.focus()

    const w = mount(Modal, {
      props: { title: 'Hello' },
      slots: { default: '<p class="inside">Body</p>' },
      attachTo: document.body,
    })
    const dialog = w.find('dialog')
    const el = dialog.element as HTMLDialogElement
    expect(el.open).toBe(true)
    expect(dialog.attributes('role')).toBe('dialog')
    const title = document.getElementById(dialog.attributes('aria-labelledby')!)
    expect(title?.tagName).toBe('H2')
    expect(title?.textContent).toBe('Hello')

    // For Escape the browser sends `cancel` to the dialog.
    const cancel = new Event('cancel', { cancelable: true })
    el.dispatchEvent(cancel)
    expect(cancel.defaultPrevented).toBe(true)
    expect(w.emitted('close')).toHaveLength(1)

    await dialog.trigger('click')
    expect(w.emitted('close')).toHaveLength(2)
    await w.find('.inside').trigger('click')
    expect(w.emitted('close')).toHaveLength(2)
    await w.find('.inside').trigger('mousedown')
    await dialog.trigger('click')
    expect(w.emitted('close')).toHaveLength(2)
    await dialog.trigger('mousedown')
    await dialog.trigger('click')
    expect(w.emitted('close')).toHaveLength(3)

    const close = w.find('button[aria-label="Close"]')
    await close.trigger('click')
    expect(w.emitted('close')).toHaveLength(4)

    expect(dialog.attributes('style')).toContain('--w: 480px')
    await w.setProps({ wide: true })
    expect(dialog.attributes('style')).toContain('--w: 760px')

    ;(close.element as HTMLElement).focus()
    w.unmount()
    expect(document.activeElement).toBe(opener)
  })
})

describe('which dialog is open', () => {
  it("a project's plugins: of one conversation, until closed", () => {
    ui.drawer = true
    openProjectPlugins('m1', 'S1', 'jira')
    const open = { dialog: 'projectPlugins', machine: 'm1', session: 'S1', query: 'jira' }
    expect(ui).toMatchObject({ ...open, drawer: false })
    openProjectPlugins('m1', 'S1')
    expect(ui.query).toBe('')
    closeDialog()
    expect(ui).toMatchObject({ dialog: 'none', machine: 'local', session: null, query: '' })
  })
})

describe('Select', () => {
  const options = [
    { id: 'a', label: 'Alpha' },
    { id: 'b', label: 'Beta', disabled: true },
    { id: 'c', label: 'Gamma', description: 'The third one' },
  ]

  function mountSelect(extra: Record<string, unknown> = {}) {
    const w = track(
      mount(Select, {
        props: {
          modelValue: 'a',
          'onUpdate:modelValue': (v: string) => w.setProps({ modelValue: v }),
          options,
          id: 'mode',
          labelledby: 'mode-label',
          ...extra,
        },
        attachTo: document.body,
      }),
    )
    return w
  }

  it('select keys skip disabled options', async () => {
    const w = mountSelect()
    const button = w.get('button#mode')
    const list = w.get('[role=listbox]')
    expect(button.attributes('aria-labelledby')).toBe('mode-label mode')
    expect(button.attributes('aria-haspopup')).toBe('listbox')
    expect(button.text()).toContain('Alpha')

    const items = w.findAll('[role=option]')
    expect(items.map((o) => o.attributes('id'))).toEqual([
      'mode-option-0',
      'mode-option-1',
      'mode-option-2',
    ])
    expect(items[1]!.attributes('aria-disabled')).toBe('true')
    expect(items[0]!.attributes('aria-disabled')).toBeUndefined()
    expect(items[2]!.text()).toContain('The third one')

    await button.trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(button.attributes('aria-expanded')).toBe('true')
    expect(document.activeElement).toBe(list.element)
    expect(list.attributes('aria-activedescendant')).toBe('mode-option-0')

    await list.trigger('keydown', { key: 'ArrowDown' })
    expect(list.attributes('aria-activedescendant')).toBe('mode-option-2')
    await list.trigger('keydown', { key: 'Enter' })
    expect(w.props('modelValue')).toBe('c')
    expect(button.attributes('aria-expanded')).toBe('false')
    expect(document.activeElement).toBe(button.element)

    await button.trigger('click')
    await flushPromises()
    await items[1]!.trigger('mousedown')
    expect(w.props('modelValue')).toBe('c')
    expect(button.attributes('aria-expanded')).toBe('true')

    await list.trigger('keydown', { key: 'ArrowUp' })
    await list.trigger('keydown', { key: 'Escape' })
    expect(button.attributes('aria-expanded')).toBe('false')
    expect(w.props('modelValue')).toBe('c')
    expect(document.activeElement).toBe(button.element)
  })

  it('closes when the page scrolls or resizes, not when the list or a field scrolls', async () => {
    const w = mountSelect()
    const button = w.get('button#mode')
    const list = w.get('[role=listbox]')
    const open = async () => {
      await button.trigger('click')
      await flushPromises()
      expect(button.attributes('aria-expanded')).toBe('true')
    }

    await open()
    list.element.dispatchEvent(new Event('scroll'))
    await nextTick()
    expect(button.attributes('aria-expanded')).toBe('true')
    // A text field scrolls its long value back as it loses the focus.
    const field = document.createElement('input')
    document.body.append(field)
    field.dispatchEvent(new Event('scroll'))
    field.remove()
    await nextTick()
    expect(button.attributes('aria-expanded')).toBe('true')
    document.body.dispatchEvent(new Event('scroll'))
    await nextTick()
    expect(button.attributes('aria-expanded')).toBe('false')

    await open()
    window.dispatchEvent(new Event('resize'))
    await nextTick()
    expect(button.attributes('aria-expanded')).toBe('false')
  })

  it('shows its icon as a chip', () => {
    const w = mountSelect({ variant: 'chip', icon: 'shield' })
    const svgs = w.get('button#mode').findAll('svg')
    expect(svgs.some((s) => s.element.innerHTML === svgHtml(iconPaths.shield))).toBe(true)
  })
})

describe('CopyBtn', () => {
  async function clickAndSee(w: VueWrapper) {
    await w.get('button').trigger('click')
    await flushPromises()
    return w.get('button').text()
  }

  it('copy button says when copying failed', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    const w = track(mount(CopyBtn, { props: { text: 'abc', label: 'Copy the id' } }))
    expect(w.get('button').attributes('aria-label')).toBe('Copy the id')
    expect(w.text()).toBe('Copy')

    const board = clipboard(() => Promise.resolve())
    expect(await clickAndSee(w)).toBe('Copied')
    expect(board!.writeText).toHaveBeenCalledWith('abc')
    vi.advanceTimersByTime(1999)
    await nextTick()
    expect(w.text()).toBe('Copied')
    vi.advanceTimersByTime(1)
    await nextTick()
    expect(w.text()).toBe('Copy')

    clipboard(() => Promise.reject(new Error('denied')))
    expect(await clickAndSee(w)).toBe("Couldn't copy")
    vi.advanceTimersByTime(2000)
    await nextTick()
    expect(w.text()).toBe('Copy')

    clipboard(undefined)
    expect(await clickAndSee(w)).toBe("Couldn't copy")
    vi.advanceTimersByTime(2000)
    await nextTick()
    expect(w.text()).toBe('Copy')
  })

  it('copy button can have its own words', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    const w = track(
      mount(CopyBtn, { props: { text: 'abc', label: 'Copy link', caption: 'Copy link' } }),
    )
    expect(w.text()).toBe('Copy link')
    clipboard(() => Promise.resolve())
    expect(await clickAndSee(w)).toBe('Copied')
    vi.advanceTimersByTime(2000)
    await nextTick()
    expect(w.text()).toBe('Copy link')
    clipboard(undefined)
    expect(await clickAndSee(w)).toBe("Couldn't copy")
    vi.advanceTimersByTime(2000)
    await nextTick()
    expect(w.text()).toBe('Copy link')
  })
})

describe('AgentLogo', () => {
  it('agent logos fall back to a terminal', () => {
    for (const kind of ['claude', 'agy', 'codex']) {
      const w = track(mount(AgentLogo, { props: { kind } }))
      expect(w.get('path').attributes('d')).toBe(agentLogos[kind]!.path)
    }
    for (const kind of ['other-kind', 'constructor']) {
      const w = track(mount(AgentLogo, { props: { kind } }))
      expect(w.get('svg').element.innerHTML).toBe(svgHtml(iconPaths.terminal))
    }
  })

  it('the codex mark takes the theme text color', () => {
    const path = track(mount(AgentLogo, { props: { kind: 'codex' } })).get('path')
    expect(path.attributes('fill')).toBe('currentColor')
    expect(path.classes()).toContain('text-fg')
  })
})

describe('ServiceLogo', () => {
  it('shows the mark of a service, and nothing for one without a mark', () => {
    for (const service of ['jira', 'bitbucket', 'slack', 'github']) {
      const w = track(mount(ServiceLogo, { props: { service } }))
      expect(w.findAll('path').map((p) => p.attributes('d'))).toEqual(
        serviceLogos[service]!.map(({ path }) => path),
      )
    }
    for (const service of ['other-service', 'constructor'])
      expect(track(mount(ServiceLogo, { props: { service } })).find('svg').exists()).toBe(false)
  })
})

describe('basics', () => {
  it('basics render', async () => {
    const icon = track(mount(Icon, { props: { name: 'copy' } }))
    expect(icon.get('svg').element.innerHTML).toBe(svgHtml(iconPaths.copy))
    expect(icon.get('svg').attributes('width')).toBe('16')

    const plain = track(mount(Btn, { slots: { default: 'Go' } }))
    expect(plain.get('button').attributes('type')).toBe('button')
    expect(plain.text()).toBe('Go')
    const marks = { default: 'bg-surface', primary: 'bg-accent', quiet: 'bg-transparent', waiting: 'bg-waiting-btn' }
    for (const [variant, cls] of Object.entries(marks)) {
      const b = track(mount(Btn, { props: { variant: variant as keyof typeof marks } }))
      expect(b.classes()).toContain(cls)
    }
    expect(track(mount(Btn, { props: { size: 'sm' } })).classes()).toContain('h-[30px]')
    expect(track(mount(Btn, { props: { size: 'md' } })).classes()).toContain('h-8')
    expect(track(mount(Btn, { props: { type: 'submit' } })).attributes('type')).toBe('submit')

    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] })
    const tooltip = track(mount(Tooltip, { attachTo: document.body }))
    const tip = tooltip.get('[role=tooltip]')
    const target = document.createElement('button')
    target.dataset.tip = 'Rename'
    document.body.append(target)

    target.focus()
    vi.advanceTimersByTime(449)
    await nextTick()
    expect(tip.text()).toBe('')
    vi.advanceTimersByTime(1)
    await nextTick()
    expect(tip.text()).toBe('Rename')

    target.blur()
    await nextTick()
    expect(tip.text()).toBe('')
  })
})
