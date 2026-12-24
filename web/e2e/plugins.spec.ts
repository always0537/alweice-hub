import { expect, signIn, test } from './helpers'

// The plugins dialog (PRD-53) on a narrow screen: that nothing in it is wider than the screen, and
// that every control can be reached, only a real layout shows. What there is to show is a fixed
// list the page is given in place of the core's (`page.route`): nothing is downloaded and no agent
// is asked.

const long = (word: string) => Array(12).fill(word).join('-')
const agents = ['A1', 'A2', 'A3'].map((id) => ({
  id,
  name: id === 'A3' ? long('account') : `agent ${id}`,
  available: true,
  reason: null,
  error: null,
}))
/** 1,700 characters, some of them a word wider than the screen. */
const longText = `${long('unbroken')} ${'Reads tickets and writes them. '.repeat(60)}`.slice(0, 1700)
const plugin = (name: string, installed: boolean, description: string) => ({
  marketplace: 'M1',
  name,
  description,
  version: '1.12.1',
  skills: 5,
  mcpServers: 1,
  claudeOnlyText: true,
  install: 'yes',
  extras: [],
  installed,
  agents: agents.map(({ id }) => ({ id, state: installed ? 'on' : 'off' })),
})
const list = {
  git: true,
  agents,
  marketplaces: [
    {
      id: 'M1',
      name: long('market'),
      url: `https://git.test/${long('group')}/${long('repo')}.git`,
      refreshedAt: '2026-12-24T15:00:00Z',
      error: `${long('path')}/marketplace.json cannot be read`,
    },
  ],
  plugins: [
    plugin(long('installed'), true, longText),
    plugin(long('offered'), false, 'First line.\nSecond line.'),
  ],
  outside: [
    { agent: 'A3', name: long('outside'), marketplace: null, version: '1.9.3', enabled: true },
  ],
  jobs: [
    {
      id: 'J1',
      kind: 'add_marketplace',
      plugin: null,
      marketplace: null,
      agent: null,
      url: `https://git.test/${long('missing')}.git`,
      state: 'failed',
      step: null,
      error: { code: 'DOWNLOAD_FAILED', message: `fatal: ${long('repository')} not found` },
      failures: [],
    },
  ],
}

test('everything fits a narrow screen and can be pressed', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.route('**/api/plugins', (route) => route.fulfill({ json: list }))
  await page.route('**/api/plugins/jobs', (route) => route.fulfill({ json: { jobs: list.jobs } }))
  await signIn(page)
  await page.setViewportSize({ width: 320, height: 640 })
  await page.getByRole('button', { name: 'Open conversation list' }).click()
  await page.getByTestId('plugins').click()
  const dialog = page.getByRole('dialog', { name: 'Plugins' })
  await expect(dialog.getByTestId('plugin')).toHaveCount(2)

  const expectToFit = async () => {
    const widths = await dialog.getByTestId('plugin-manager').evaluate((el) => {
      let box = el.parentElement!
      while (getComputedStyle(box).overflowY !== 'auto') box = box.parentElement!
      return [box, document.documentElement].map((e) => [e.scrollWidth, e.clientWidth] as const)
    })
    for (const [content, shown] of widths) expect(content).toBeLessThanOrEqual(shown)
  }
  await expectToFit()

  // Only the description longer than two lines is cut.
  const more = dialog.getByTestId('plugin-more')
  await expect(more).toHaveCount(1)
  const heights = () =>
    dialog.getByTestId('plugin-description').evaluateAll((all) => all.map((e) => e.clientHeight))
  const [cut, whole] = await heights()
  expect(cut).toBe(whole)
  await more.click()
  await expect(more).toHaveText('Show less')
  await expect(more).toBeFocused()
  expect((await heights())[0]).toBeGreaterThan(10 * cut!)
  await expectToFit()
  await more.click()
  await expect(more).toHaveText('Show more')
  await expect(more).toBeInViewport({ ratio: 1 })
  expect((await heights())[0]).toBe(cut)

  const switches = dialog.getByRole('switch')
  await expect(switches).toHaveCount(3)
  for (const control of [
    dialog.getByTestId('marketplace-add'),
    dialog.getByTestId('marketplace-refresh'),
    dialog.getByTestId('marketplace-remove'),
    dialog.getByTestId('plugin-remove'),
    dialog.getByTestId('plugin-install'),
    ...(await switches.all()),
  ]) {
    await control.click({ trial: true })
  }
})
