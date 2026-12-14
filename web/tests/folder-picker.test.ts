// The folder picker, mounted on its own: it walks the core's GET /api/dirs listings.
import { afterEach, describe, expect, it } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import FolderPicker from '../src/components/ui/FolderPicker.vue'
import { answer, calls, error, useFakeCore } from './harness'

useFakeCore()

let picker: VueWrapper | undefined
afterEach(() => {
  picker?.unmount()
  picker = undefined
})

async function settle() {
  for (let i = 0; i < 5; i++) await flushPromises()
}

async function openPicker(start?: string) {
  picker = mount(FolderPicker, {
    props: start === undefined ? {} : { start },
    attachTo: document.body,
  })
  await settle()
  return picker
}

const listing = (path: string, parent: string | null, dirs: string[], roots = ['/']) => ({
  status: 200,
  body: { path, parent, dirs, roots },
})
const dirCalls = () => calls.filter((c) => c.path.startsWith('/api/dirs')).map((c) => c.path)
const entries = () => picker!.findAll('[data-test=folder-entry]').map((e) => e.text())
const pathField = () => picker!.find<HTMLInputElement>('#folder-path')

describe('folder picker', () => {
  it('folder picker lists, enters, goes up and picks', async () => {
    answer('GET /api/dirs?path=', listing('/h', '/', ['work', '.config']))
    answer('GET /api/dirs?path=%2Fh%2Fwork', listing('/h/work', '/h', []))
    answer('GET /api/dirs?path=%2Fh', listing('/h', '/', ['work', '.config']))
    answer('GET /api/dirs?path=%2F', listing('/', null, ['h']))

    // No start: the home folder.
    await openPicker()
    expect(dirCalls()).toEqual(['/api/dirs?path='])
    expect(picker!.find('h2').text()).toBe('Choose a folder')
    expect(entries()).toEqual(['work', '.config'])
    expect(pathField().element.value).toBe('/h')
    expect(picker!.find('[data-test=folder-up]').attributes('disabled')).toBeUndefined()
    expect(picker!.find('[data-test=folder-error]').exists()).toBe(false)

    // Into a subfolder, which has none of its own.
    await picker!.findAll('[data-test=folder-entry]')[0]!.trigger('click')
    await settle()
    expect(dirCalls().at(-1)).toBe('/api/dirs?path=%2Fh%2Fwork')
    expect(pathField().element.value).toBe('/h/work')
    expect(entries()).toEqual([])
    expect(picker!.text()).toContain('No folders here.')

    // Up, twice: at the top there is no further up.
    await picker!.find('[data-test=folder-up]').trigger('click')
    await settle()
    expect(dirCalls().at(-1)).toBe('/api/dirs?path=%2Fh')
    expect(pathField().element.value).toBe('/h')
    await picker!.find('[data-test=folder-up]').trigger('click')
    await settle()
    expect(pathField().element.value).toBe('/')
    expect(picker!.find('[data-test=folder-up]').attributes('disabled')).toBeDefined()

    // Entering from the root doesn't double the separator.
    answer('GET /api/dirs?path=%2Fh', listing('/h', '/', ['work']))
    await picker!.findAll('[data-test=folder-entry]')[0]!.trigger('click')
    await settle()
    expect(dirCalls().at(-1)).toBe('/api/dirs?path=%2Fh')

    // Use this folder gives the folder shown.
    await picker!.find('[data-test=folder-pick]').trigger('click')
    expect(picker!.emitted('pick')).toEqual([['/h']])
    expect(picker!.emitted('close')).toBeUndefined()
  })

  it('folder picker opens at the start folder, with Windows paths and drives', async () => {
    answer(
      'GET /api/dirs?path=C%3A%5CUsers',
      listing('C:\\Users', 'C:\\', ['me'], ['C:\\', 'D:\\']),
    )
    answer('GET /api/dirs?path=C%3A%5CUsers%5Cme', listing('C:\\Users\\me', 'C:\\Users', []))
    answer('GET /api/dirs?path=D%3A%5C', listing('D:\\', null, ['work'], ['C:\\', 'D:\\']))
    await openPicker('C:\\Users')
    expect(dirCalls()).toEqual(['/api/dirs?path=C%3A%5CUsers'])

    await picker!.findAll('[data-test=folder-entry]')[0]!.trigger('click')
    await settle()
    expect(dirCalls().at(-1)).toBe('/api/dirs?path=C%3A%5CUsers%5Cme')

    // More than one root: a button for each.
    await picker!.find('[data-test=folder-up]').trigger('click')
    await settle()
    const drives = picker!.find('[role=group]')
    expect(drives.attributes('aria-label')).toBe('Drives')
    expect(drives.findAll('button').map((b) => b.text())).toEqual(['C:\\', 'D:\\'])
    await drives.findAll('button')[1]!.trigger('click')
    await settle()
    expect(dirCalls().at(-1)).toBe('/api/dirs?path=D%3A%5C')
    expect(entries()).toEqual(['work'])
  })

  it('folder picker falls back to home when the start folder fails', async () => {
    answer('GET /api/dirs?path=%2Fgone', error(400, 'DIR_NOT_FOUND', '/gone is not a folder.'))
    answer('GET /api/dirs?path=', listing('/h', '/', ['work']))
    await openPicker('/gone')
    expect(dirCalls()).toEqual(['/api/dirs?path=%2Fgone', '/api/dirs?path='])
    expect(pathField().element.value).toBe('/h')
    expect(entries()).toEqual(['work'])
    expect(picker!.find('[data-test=folder-error]').exists()).toBe(false)
  })

  it('folder picker shows why a folder could not be opened', async () => {
    answer('GET /api/dirs?path=', listing('/h', '/', ['work']))
    answer('GET /api/dirs?path=%2Fnope', error(400, 'DIR_NOT_FOUND', '/nope is not a folder.'))
    await openPicker()

    // A path typed in, then Enter: the core's message, and the last listing stays.
    await pathField().setValue('/nope')
    await pathField().trigger('keydown', { key: 'Enter' })
    await settle()
    const shown = picker!.find('[data-test=folder-error]')
    expect(shown.text()).toBe('/nope is not a folder.')
    expect(shown.attributes('role')).toBe('alert')
    expect(entries()).toEqual(['work'])

    // Go opens what is typed; a listing that works clears the message.
    await pathField().setValue('')
    const go = picker!.findAll('button').find((b) => b.text() === 'Go')!
    await go.trigger('click')
    await settle()
    expect(dirCalls().at(-1)).toBe('/api/dirs?path=')
    expect(picker!.find('[data-test=folder-error]').exists()).toBe(false)

    // Cancel closes without a pick.
    await picker!.findAll('button').find((b) => b.text() === 'Cancel')!.trigger('click')
    expect(picker!.emitted('close')).toHaveLength(1)
    expect(picker!.emitted('pick')).toBeUndefined()
  })

  it('folder picker: an empty start that fails shows the message', async () => {
    answer('GET /api/dirs?path=', error(400, 'NO_HOME', 'No home folder.'))
    await openPicker()
    expect(dirCalls()).toEqual(['/api/dirs?path='])
    expect(picker!.find('[data-test=folder-error]').text()).toBe('No home folder.')
    expect(picker!.find('[data-test=folder-pick]').attributes('disabled')).toBeDefined()
    expect(picker!.find('[data-test=folder-up]').attributes('disabled')).toBeDefined()
  })
})

describe("another machine's folders (PRD-33)", () => {
  it('lists the folders of the machine given (V23)', async () => {
    answer('GET /api/machines/a/api/dirs?path=%2Fsrv', listing('/srv', '/', ['app']))
    picker = mount(FolderPicker, { props: { start: '/srv', machine: 'a' }, attachTo: document.body })
    await settle()
    expect(calls.map((c) => c.path)).toEqual(['/api/machines/a/api/dirs?path=%2Fsrv'])
    expect(entries()).toEqual(['app'])
  })
})
