import type { Locator, Page } from '@playwright/test'
import { expect, openSettings, signIn, test } from './helpers'

// The plugins page (PRD-53, PRD-55, PRD-63): that nothing in it is wider than the screen, that every
// control can be reached, and that the focus shows, only a real layout and keyboard tell. What there is to show
// is a fixed list the page is given in place of the core's (`page.route`): nothing is downloaded
// and no agent is asked.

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
const newer = long('9')
const plugin = (name: string, installed: boolean, description: string, over = {}) => ({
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
  update: installed
    ? { version: newer, blocked: null, extras: [], addsMcpServers: 2 }
    : null,
  updateError: installed ? `fatal: ${long('unreachable')}` : null,
  agents: agents.map(({ id }) => ({
    id,
    state: installed ? 'on' : 'off',
    old: null,
    pending: null,
  })),
  move: null,
  ...over,
})
const own = (id: string, over = {}) => ({
  id,
  version: long('8'),
  blocked: null,
  from: 'qa',
  unknownSource: false,
  savedData: true,
  alsoHub: false,
  stays: long('other'),
  ...over,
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
    plugin(long('installed'), true, longText, {
      agents: [
        { id: 'A1', state: 'on', old: { version: long('7') }, pending: null },
        {
          id: 'A2',
          state: 'on',
          old: null,
          pending: { ownLeft: true, error: `${long('folder')} is locked` },
        },
        { id: 'A3', state: 'on', old: null, pending: null },
      ],
    }),
    plugin(long('second'), true, 'First line.\nSecond line.'),
    plugin(long('offered'), false, 'First line.\nSecond line.', {
      agents: [
        { id: 'A1', state: 'off', old: null, pending: null },
        { id: 'A2', state: 'outside_on', old: null, pending: null },
        { id: 'A3', state: 'outside_on', old: null, pending: null },
      ],
      move: {
        version: newer,
        unchecked: true,
        agents: [own('A2', { blocked: 'other_source', from: long('team') }), own('A3')],
        others: ['A1'],
      },
    }),
    plugin(long('stuck'), false, 'First line.', {
      install: 'extras',
      extras: ['agents'],
      agents: [{ id: 'A3', state: 'outside_off', old: null, pending: null }],
    }),
    plugin(long('new'), false, 'First line.'),
  ],
  outside: [
    {
      agent: 'A3',
      kind: 'own',
      name: long('outside'),
      marketplace: long('elsewhere'),
      version: '1.9.3',
      enabled: true,
    },
  ],
  checks: [{ marketplace: 'M1', checking: false, error: `fatal: ${long('host')} not found` }],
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

const NARROW = { width: 320, height: 640 }
const DESKTOP = { width: 1280, height: 800 }

/** The page open on `list`, on a screen of this size. */
async function open(page: Page, size: typeof NARROW): Promise<Locator> {
  await page.setViewportSize(DESKTOP)
  await page.route('**/api/plugins', (route) => route.fulfill({ json: list }))
  await page.route('**/api/plugins/jobs', (route) =>
    route.fulfill({ json: { jobs: list.jobs, checks: list.checks } }),
  )
  await page.route('**/api/plugins/check', (route) => route.fulfill({ status: 202 }))
  await signIn(page)
  await page.setViewportSize(size)
  if (size === NARROW) await page.getByRole('button', { name: 'Open conversation list' }).click()
  const dialog = await openSettings(page, 'plugins')
  await expect(dialog.getByTestId('plugin')).toHaveCount(5)
  return dialog
}

async function expectNoSideways(dialog: Locator) {
  const widths = await dialog.getByTestId('plugin-manager').evaluate((el) => {
    let box = el.parentElement!
    while (getComputedStyle(box).overflowY !== 'auto') box = box.parentElement!
    return [box, document.documentElement].map((e) => [e.scrollWidth, e.clientWidth] as const)
  })
  for (const [content, shown] of widths) expect(content).toBeLessThanOrEqual(shown)
}

test('everything fits a narrow screen and can be pressed', async ({ page }) => {
  const dialog = await open(page, NARROW)
  const expectToFit = () => expectNoSideways(dialog)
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
  await expect(switches).toHaveCount(6)
  for (const control of [
    dialog.getByTestId('marketplace-add'),
    dialog.getByTestId('marketplace-refresh'),
    dialog.getByTestId('marketplace-remove'),
    dialog.getByTestId('plugin-update-all'),
    ...(await dialog.getByTestId('plugin-remove').all()),
    ...(await dialog.getByTestId('plugin-update').all()),
    ...(await dialog.getByTestId('plugin-settle').all()),
    dialog.getByTestId('plugins-panel-installed').getByTestId('plugin-install'),
    ...(await switches.all()),
  ]) {
    await control.click({ trial: true })
  }
  for (const one of await switches.all()) {
    expect((await one.boundingBox())!.height).toBeGreaterThanOrEqual(32)
  }

  await dialog.getByTestId('plugin-move').click()
  await expect(dialog.getByTestId('plugin-cancel-move')).toBeFocused()
  await expectToFit()
  await dialog.getByTestId('plugin-cancel-move').click({ trial: true })
  await dialog.getByTestId('plugin-confirm-move').click({ trial: true })
})

for (const size of [NARROW, DESKTOP]) {
  test(`the keyboard reaches the tabs and the agents: ${size.width}px wide`, async ({ page }) => {
    const dialog = await open(page, size)
    await page.route('**/api/plugins/installed/*/agents/*', () => {
      // Never answered: what a press shows does not wait for it.
    })
    await expectNoSideways(dialog)

    const ring = (el: Locator) => el.evaluate((e) => getComputedStyle(e).boxShadow)
    /** Goes on with Tab until `el` has the focus, which has to show. */
    async function tabTo(el: Locator) {
      const before = await ring(el)
      for (let i = 0; i < 30; i++) {
        await page.keyboard.press('Tab')
        if (await el.evaluate((e) => e === document.activeElement)) break
      }
      await expect(el).toBeFocused()
      await expect.poll(() => ring(el)).not.toBe(before)
      await expect(el).toBeInViewport({ ratio: 1 })
    }
    const installed = dialog.getByTestId('plugins-tab-installed')
    const others = dialog.getByTestId('plugins-tab-not-installed')
    await dialog.getByTestId('plugin-search').focus()
    await tabTo(installed)
    await page.keyboard.press('ArrowRight')
    await expect(others).toBeFocused()
    await expect(others).toHaveAttribute('aria-selected', 'true')
    await expect(dialog.getByTestId('plugins-panel-not-installed')).toBeVisible()
    await expect(dialog.getByTestId('plugins-panel-installed')).toBeHidden()
    await expectNoSideways(dialog)
    await page.keyboard.press('ArrowLeft')
    await expect(installed).toBeFocused()

    const row = dialog.getByTestId('plugin').nth(1)
    const [first, second] = [row.getByRole('switch').nth(0), row.getByRole('switch').nth(1)]
    await tabTo(first)
    const place = await second.boundingBox()
    await page.keyboard.press('Space')
    await expect(first).toHaveAttribute('aria-checked', 'false')
    await expect(first).toHaveAttribute('aria-busy', 'true')
    await expect(first).toBeFocused()
    // The ones after it do not move.
    expect(await second.boundingBox()).toEqual(place)
    await page.keyboard.press('Space')
    await expect(first).toHaveAttribute('aria-checked', 'true')
    await expectNoSideways(dialog)
  })
}
