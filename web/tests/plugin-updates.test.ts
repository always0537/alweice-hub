// The plugins dialog (PRD-55): looking for newer plugins, updating them, and agents that are behind.
import { describe, expect, it } from 'vitest'
import type { MachineView } from '../src/api'
import { answer, calls, error, later, settle } from './harness'
import {
  change,
  dialog,
  has,
  inside,
  listed,
  machine,
  market,
  marketRow,
  openPlugins,
  openWith,
  pick,
  plugin,
  press,
  remote,
  row,
  rowNames,
  sent,
  textOf,
  usePlugins,
} from './plugins-helpers'

usePlugins()

const CHECK = 'POST /api/plugins/check'
const FEATURES = ['files', 'plugins', 'plugin-updates']
const newer = (id: string, over: Partial<MachineView> = {}) =>
  machine(id, { features: FEATURES, ...over })

describe('looking for newer plugins', () => {
  it('asks for a check when it opens', async () => {
    await openWith(newer('a'), machine('b'))
    expect(sent(CHECK).map((c) => c.body)).toEqual(['{}'])
    for (const id of ['a', 'b']) answer(`GET ${remote(id)}/plugins`, listed())
    await pick('box-a')
    expect(sent(`POST ${remote('a')}/plugins/check`)).toHaveLength(1)
    await pick('box-b')
    expect(sent(`POST ${remote('b')}/plugins/check`)).toEqual([])
    await pick('This computer')
    expect(sent(CHECK)).toHaveLength(2)

    await change(true)
    await change(false)
    expect(sent(CHECK)).toHaveLength(2)
    await dialog().get('button[aria-label=Close]').trigger('click')
    await press('plugins')
    expect(sent(CHECK)).toHaveLength(3)
  })

  it('asks for a check when it opens: nothing waits for the answer', async () => {
    const check = later()
    answer(CHECK, check.reply)
    await openPlugins({ plugins: [plugin('jira')] })
    expect(rowNames()).toEqual(['jira'])
    answer('POST /api/plugins/installed', 'pending')
    await inside('jira', 'plugin-install')
    expect(row('jira').get('[data-test=plugin-install]').text()).toBe('Waiting…')

    check.give(error(500, 'INTERNAL', 'the core said'))
    await settle()
    expect(rowNames()).toEqual(['jira'])
    expect(has('plugin-failure')).toBe(false)
    expect(has('plugins-error')).toBe(false)
    expect(dialog().text()).not.toContain('the core said')
    expect(calls.filter((c) => c.path === '/api/plugins/check')).toHaveLength(1)
  })

  it('what a marketplace says', async () => {
    const refreshedAt = new Date(Date.now() - 5 * 60_000 - 1000).toISOString()
    const checks = [{ marketplace: 'M1', checking: true, error: null }]
    await openPlugins({
      marketplaces: [market('M1', { refreshedAt }), market('M2', { refreshedAt })],
      checks,
    })
    const checked = (id: string) => marketRow(id).get('[data-test=marketplace-checked]').text()
    const why = (id: string) => marketRow(id).find('[data-test=marketplace-check-error]')
    expect([checked('M1'), checked('M2')]).toEqual(['Checking for updates…', 'Checked 5m ago'])
    expect(why('M1').exists()).toBe(false)

    await change(false, {
      checks: [{ marketplace: 'M1', checking: false, error: 'fatal: <b>no</b>' }],
    })
    expect(checked('M1')).toBe('Checked 5m ago')
    expect(why('M1').text()).toBe("Couldn't check for updates: fatal: <b>no</b>")
    expect(why('M2').exists()).toBe(false)
  })

  it('a Hub that cannot update plugins', async () => {
    await openWith(newer('a'), machine('b'))
    expect(has('plugins-need-newer-hub')).toBe(false)
    for (const id of ['a', 'b']) answer(`GET ${remote(id)}/plugins`, listed())
    await pick('box-a')
    expect(has('plugins-need-newer-hub')).toBe(false)
    expect(has('marketplace-checked')).toBe(true)
    await pick('box-b')
    expect(textOf('plugins-need-newer-hub')).toBe(
      'Update the Hub on box-b in Machines to update or move plugins.',
    )
    expect(rowNames()).toEqual(['here'])
    expect(has('marketplace-checked')).toBe(false)
  })
})
