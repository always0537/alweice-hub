import type { Locator, Page } from '@playwright/test'
import { expect, openSettings, signIn, test } from './helpers'

// The plugins page (PRD-53, PRD-55, PRD-63, PRD-64): that nothing in it is wider than the screen, that
// every control can be reached and is in the same place in every row, and what a mouse, a finger and the
// keyboard do with the "i", only a real browser tells. What there is to show is fixed: the page is given
// it in place of the core's (`page.route`), so nothing is downloaded and no agent is asked.

const long = (word: string) => Array(12).fill(word).join('-')
const agents = ['A1', 'A2', 'A3'].map((id) => ({
  id,
  name: id === 'A3' ? long('account') : `agent ${id}`,
  kind: 'claude',
  kindName: 'Claude Code',
  available: true,
  reason: null,
}))
/** 1,700 characters, some of them a word wider than the screen. */
const longText = `${long('unbroken')} ${'Reads tickets and writes them. '.repeat(60)}`.slice(0, 1700)
const newer = { version: long('9'), blocked: null, extras: [], addsMcpServers: 2 }
type State = [state: string, pending?: { error: string | null }]
const inAgents = (...states: State[]) =>
  states.map(([state, pending = null], i) => ({ id: agents[i]!.id, state, pending }))
const plugin = (name: string, over = {}) => ({
  marketplace: 'M1',
  name,
  description: 'First line.\nSecond line.',
  version: '1.12.1',
  skills: 5,
  mcpServers: 1,
  claudeOnlyText: true,
  install: 'yes',
  extras: [],
  installed: false,
  removing: null,
  update: null,
  updateError: null,
  agents: inAgents(['unknown'], ['unknown'], ['unknown']),
  ...over,
})
const installed = (name: string, over = {}) =>
  plugin(name, {
    installed: true,
    autoUpdate: true,
    agents: inAgents(['on'], ['off'], ['on']),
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
      autoUpdate: true,
    },
  ],
  plugins: [
    installed('jira', {
      description: longText,
      update: newer,
      autoError: { code: 'DOWNLOAD_FAILED', message: `fatal: ${long('remote')} not found` },
    }),
    installed(long('installed'), {
      update: newer,
      updateError: `fatal: ${long('unreachable')}`,
      agents: inAgents(['on'], ['off', { error: `${long('folder')} is locked` }], ['unknown']),
    }),
    installed('docs'),
    installed('left', { removing: { error: `agent A1: ${long('folder')} is locked` } }),
    plugin(long('offered')),
    plugin('stuck', { install: 'extras', extras: ['agents'] }),
    plugin('new', { install: 'unchecked', version: null }),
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
const found = (name: string, over = {}) => ({
  name,
  marketplace: 'qa',
  version: long('8'),
  enabled: true,
  kind: 'own',
  project: false,
  move: null,
  blocked: 'no_marketplace',
  extras: [],
  ...over,
})
const movable = (name: string) =>
  found(name, {
    blocked: null,
    move: {
      marketplace: 'M1',
      plugin: name,
      version: newer.version,
      unchecked: true,
      savedData: true,
      unknownSource: true,
      alsoHub: false,
      stays: long('other'),
      others: ['A1', 'A2'],
    },
  })
const outside: Record<string, unknown> = {
  A1: { error: null, plugins: [found('mine'), movable('novel'), found(long('outside')), movable(long('own'))] },
  A2: { error: `${long('settings')} cannot be read`, plugins: [] },
  A3: { error: null, plugins: [found(long('installed'), { enabled: false, marketplace: long('elsewhere') })] },
}

const NARROW = { width: 320, height: 640 }
const PHONE = { width: 390, height: 844 }
const DESKTOP = { width: 1280, height: 800 }

/** The page open on `shown`, on a screen of this size. */
async function open(page: Page, size: typeof NARROW, shown = list): Promise<Locator> {
  await page.setViewportSize(DESKTOP)
  await page.route('**/api/plugins/hub', (route) => route.fulfill({ json: shown }))
  await page.route('**/api/plugins/outside/*', (route) =>
    route.fulfill({ json: outside[route.request().url().split('/').at(-1)!] }),
  )
  await page.route('**/api/plugins/jobs', (route) =>
    route.fulfill({ json: { jobs: list.jobs, checks: list.checks } }),
  )
  await page.route('**/api/plugins/check', (route) => route.fulfill({ status: 202 }))
  await signIn(page)
  await page.setViewportSize(size)
  if (size !== DESKTOP) await page.getByRole('button', { name: 'Open conversation list' }).click()
  const dialog = await openSettings(page, 'plugins')
  await expect(dialog.getByTestId('plugins-tab-installed')).toHaveText(`Installed (${shown.plugins.filter((one) => one.installed).length})`)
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

const boxOf = async (el: Locator) => (await el.boundingBox())!
const boxesOf = async (all: Locator) => Promise.all((await all.all()).map(boxOf))
/** The words in `all` that go on in another line. */
const brokenIn = (all: Locator) =>
  all.evaluateAll((els) =>
    els.flatMap((el) => {
      const text = document.createTreeWalker(el, NodeFilter.SHOW_TEXT).nextNode() as Text
      return [...text.data.matchAll(/\S+/g)].flatMap(({ 0: word, index }) => {
        const range = document.createRange()
        range.setStart(text, index)
        range.setEnd(text, index + word.length)
        return new Set([...range.getClientRects()].map((rect) => rect.top)).size > 1 ? [word] : []
      })
    }),
  )
/** All of `values` are the same, but for parts of a pixel. */
function expectSame(values: number[]) {
  expect(values.length).toBeGreaterThan(1)
  for (const value of values) expect(Math.abs(value - values[0]!)).toBeLessThan(1)
}

for (const size of [NARROW, DESKTOP]) {
  test(`everything fits, can be pressed and is in line: ${size.width}px wide`, async ({ page }) => {
    const dialog = await open(page, size)
    const at = (test: string) => dialog.getByTestId(test).filter({ visible: true })
    /** Each can be pressed, and all end at the same place. */
    async function expectInLine(test: string) {
      for (const one of await at(test).all()) await one.click({ trial: true })
      expectSame((await boxesOf(at(test))).map((box) => box.x + box.width))
    }

    await expectNoSideways(dialog)
    for (const test of ['plugin-update', 'plugin-remove', 'plugin-install']) {
      if (test === 'plugin-install') await expect(at(test)).toHaveCount(1)
      else await expectInLine(test)
    }
    const switches = dialog.getByTestId('plugin-agent').locator('button')
    await expect(switches).toHaveCount(9)
    const boxes = await boxesOf(switches)
    expectSame(boxes.map((box) => box.width))
    for (const box of boxes) expect(box.height).toBeGreaterThanOrEqual(32)
    for (const i of [0, 1, 2]) expectSame([0, 3, 6].map((row) => boxes[row + i]!.x))
    // The last of the first column.
    const auto = await boxOf(at('plugin-auto-update').first())
    const isBeside = boxes[0]!.y < auto.y + auto.height
    expect(isBeside).toBe(size === DESKTOP)
    for (const one of await switches.all()) await one.click({ trial: true, force: true })
    const autos = at('plugin-auto-update').getByRole('switch')
    await expect(autos).toHaveCount(3)
    for (const one of await autos.all()) await one.click({ trial: true })
    for (const test of ['info-tip', 'plugin-settle', 'plugin-try-again', 'plugin-update-all']) {
      for (const one of await at(test).all()) await one.click({ trial: true })
    }
    for (const box of await boxesOf(at('info-tip'))) {
      expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(32)
    }
    await at('plugin-remove').first().click()
    await expect(at('plugin-cancel-remove')).toBeFocused()
    await at('plugin-confirm-remove').click({ trial: true })
    await expectNoSideways(dialog)

    await at('marketplaces-button').click()
    for (const test of ['marketplace-refresh', 'marketplace-remove', 'marketplace-add']) {
      await at(test).click({ trial: true })
    }
    await at('marketplace-auto-update').getByRole('switch').click({ trial: true })
    await expectNoSideways(dialog)
    await at('marketplaces-button').click()

    await at('plugins-tab-not-installed').click()
    await expect(at('plugin-cant-install')).toHaveCount(1)
    await expectInLine('plugin-install')
    await expectNoSideways(dialog)

    await at('plugins-tab-outside').click()
    await expect(at('outside-plugin')).toHaveCount(4)
    await expectInLine('plugin-move')
    await expectNoSideways(dialog)
    await at('plugin-move').first().click()
    await expect(at('plugin-cancel-move')).toBeFocused()
    await at('plugin-cancel-move').click({ trial: true })
    await at('plugin-confirm-move').click({ trial: true })
    await expectNoSideways(dialog)
    for (const agent of await at('outside-agent').all()) {
      await agent.click()
      await expectNoSideways(dialog)
    }
    await at('outside-agent').nth(1).click()
    await at('outside-retry').click({ trial: true })
  })

  test(`the keyboard reaches everything: ${size.width}px wide`, async ({ page }) => {
    const dialog = await open(page, size)
    await page.route('**/api/plugins/installed/*/agents/*', () => {
      // Never answered: what a press shows does not wait for it.
    })
    /** What shows the focus: the "i" does so inside its larger place to press. */
    const ring = (el: Locator) =>
      el.evaluate((e) =>
        [e, e.firstElementChild ?? e]
          .map((one) => getComputedStyle(one))
          .map(({ boxShadow, outline }) => `${boxShadow} ${outline}`)
          .join(),
      )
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
    const tab = (name: string) => dialog.getByTestId(`plugins-tab-${name}`)
    const markets = dialog.getByTestId('marketplaces-button')
    await markets.focus()
    await page.keyboard.press('Enter')
    await tabTo(dialog.getByTestId('marketplace-auto-update').getByRole('switch'))
    await markets.focus()
    await page.keyboard.press('Enter')
    await tabTo(tab('installed'))
    for (const name of ['not-installed', 'outside', 'installed']) {
      await page.keyboard.press('ArrowRight')
      await expect(tab(name)).toBeFocused()
      await expect(tab(name)).toHaveAttribute('aria-selected', 'true')
      await expect(dialog.getByTestId(`plugins-panel-${name}`)).toBeVisible()
      await expect(dialog.getByRole('tabpanel')).toHaveCount(1)
    }

    // The second row says that an agent has a copy of its own.
    const row = dialog.getByTestId('plugin').nth(1)
    const tip = row.getByTestId('info-tip')
    const panel = row.getByTestId('info-panel')
    await tabTo(tip)
    await page.keyboard.press('Enter')
    await expect(panel).toBeVisible()
    await expect(tip).toBeFocused()
    await tabTo(panel.getByTestId('plugin-own-copy'))
    await page.keyboard.press('Escape')
    await expect(panel).toBeHidden()
    await expect(tip).toBeFocused()
    await expect(dialog).toBeVisible()

    await tabTo(row.getByTestId('plugin-auto-update').getByRole('switch'))
    const switches = row.getByTestId('plugin-agent').getByRole('switch')
    await tabTo(switches.nth(0))
    const place = await switches.nth(1).boundingBox()
    await page.keyboard.press('Space')
    await expect(switches.nth(0)).toHaveAttribute('aria-checked', 'false')
    await expect(switches.nth(0)).toHaveAttribute('aria-busy', 'true')
    await expect(switches.nth(0)).toBeFocused()
    // The ones after it do not move.
    expect(await switches.nth(1).boundingBox()).toEqual(place)
    await page.keyboard.press('Space')
    await expect(switches.nth(0)).toHaveAttribute('aria-checked', 'true')

    await tip.focus()
    await page.keyboard.press('Space')
    await tabTo(panel.getByTestId('plugin-own-copy'))
    await page.keyboard.press('Enter')
    const agentTabs = dialog.getByTestId('outside-agent')
    await expect(agentTabs.nth(2)).toBeFocused()
    await expect(dialog.getByTestId('outside-plugin')).toHaveCount(1)
    await page.keyboard.press('ArrowRight')
    await expect(agentTabs.nth(0)).toBeFocused()
    await expect(dialog.getByTestId('outside-plugin')).toHaveCount(4)
    await expectNoSideways(dialog)
  })
}

test('the "i" stays open after the scroll that its own focus made, and closes on the next', async ({ page }) => {
  const dialog = await open(page, NARROW)
  const row = dialog.getByTestId('plugin').nth(1)
  const panel = row.getByTestId('info-panel')
  const tip = row.getByTestId('info-tip')
  const list = await tip.evaluateHandle((el) => {
    let box = el.parentElement!
    while (getComputedStyle(box).overflowY !== 'auto') box = box.parentElement!
    return box
  })
  // Focused and pressed in one go: the browser tells of the scroll only after both.
  const scrolled = await tip.evaluate(async (el: HTMLElement, box) => {
    const before = box.scrollTop
    const told = new Promise((resolve) => box.addEventListener('scroll', resolve, { once: true }))
    el.focus()
    el.click()
    const by = box.scrollTop - before
    if (by !== 0) await told
    return by
  }, list)
  expect(scrolled).not.toBe(0)
  await expect(panel).toBeVisible()
  await list.evaluate((box) => box.scrollBy(0, -20))
  await expect(panel).toBeHidden()
})

test('a mouse opens the "i" by being over it, and can go into it', async ({ page }) => {
  const dialog = await open(page, DESKTOP)
  const row = dialog.getByTestId('plugin').first()
  const panel = row.getByTestId('info-panel')
  await row.getByTestId('info-tip').hover()
  await expect(panel).toBeVisible()
  const box = await boxOf(panel)
  expect(box.width).toBeLessThanOrEqual(360)
  expect(box.y + box.height).toBeLessThanOrEqual(DESKTOP.height)
  await panel.hover()
  await page.mouse.wheel(0, 200)
  await expect.poll(() => panel.evaluate((el) => el.scrollTop)).toBeGreaterThan(0)
  await expect(panel).toBeVisible()
  await dialog.getByTestId('plugin-search').hover()
  await expect(panel).toBeHidden()

  // Nothing in it has the focus, and Escape closes only it.
  await row.getByTestId('info-tip').hover()
  await expect(panel).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(panel).toBeHidden()
  await expect(dialog).toBeVisible()
})

test.describe('with a finger', () => {
  test.use({ hasTouch: true })

  test('a tap opens the "i", and one elsewhere closes it', async ({ page }) => {
    const dialog = await open(page, NARROW)
    const [first, second] = [0, 1].map((i) => dialog.getByTestId('plugin').nth(i))
    const panel = first!.getByTestId('info-panel')
    await first!.getByTestId('info-tip').tap()
    await expect(panel).toBeVisible()
    const box = await boxOf(panel)
    expect(box.x).toBeGreaterThanOrEqual(0)
    expect(box.x + box.width).toBeLessThanOrEqual(NARROW.width)
    expect(box.y).toBeGreaterThanOrEqual(0)
    expect(box.y + box.height).toBeLessThanOrEqual(NARROW.height)
    // A tap in it is not one elsewhere.
    await panel.tap({ position: { x: 10, y: 10 } })
    await expect(panel).toBeVisible()
    await dialog.getByTestId('settings-heading').tap()
    await expect(panel).toBeHidden()

    await first!.getByTestId('info-tip').tap()
    await expect(panel).toBeVisible()
    await first!.getByTestId('info-tip').tap()
    await expect(panel).toBeHidden()
    await second!.getByTestId('info-tip').tap()
    await expect(second!.getByTestId('info-panel')).toBeVisible()
  })
})

test.describe('one project', () => {
  const kinds = [
    ['claude', 'Claude Code'],
    ['claude', 'Claude Code'],
    ['agy', 'Antigravity CLI'],
    ['codex', 'Codex'],
  ]
  const accounts = kinds.map(([kind, kindName], i) => ({
    ...agents[0]!,
    id: `A${i + 1}`,
    name: ['work', 'weichung', 'agy', 'codex'][i]!,
    kind: kind!,
    kindName: kindName!,
  }))
  const states = (...all: string[]) =>
    all.map((state, i) => ({ id: accounts[i]!.id, state, pending: null }))
  const HUB = 'd:\\work\\alweice-hub\\.git'
  const projects = [
    {
      key: HUB,
      name: 'alweice-hub',
      root: 'D:\\work\\alweice-hub',
      set: { claude: { jira: false }, codex: { jira: true, [long('installed')]: false } },
      problems: { agy: ['untrusted', 'busy'], codex: ['tracked'] } as Record<string, string[]>,
    },
    {
      key: long('other'),
      name: long('project'),
      root: `D:\\work\\${long('folder')}`,
      set: {},
      problems: {},
    },
  ]
  const shown = {
    ...list,
    agents: accounts,
    projects,
    plugins: [
      installed('jira', { agents: states('on', 'on', 'cant_use', 'off'), update: newer }),
      installed('docs', { agents: states('on', 'off', 'on', 'off') }),
      installed(long('installed'), { agents: states('on', 'on', 'on', 'on') }),
      installed('left', { removing: { error: null }, agents: states('on', 'on', 'on', 'on') }),
    ],
    checks: [],
    jobs: [],
  }
  const ofProject = { marketplace: 'team-tools', version: '1.12.1', project: true }
  const own = {
    error: null,
    plugins: [
      found('mine'),
      { ...movable('review'), ...ofProject },
      found('lint', { ...ofProject, enabled: false, blocked: 'tracked' }),
      found(long('own'), { ...ofProject, blocked: 'agent_folder' }),
    ],
  }

  async function openProject(page: Page, size: typeof NARROW, hub = shown) {
    const dialog = await open(page, size, hub)
    await page.route('**/api/plugins/outside/*?project=*', (route) => route.fulfill({ json: own }))
    await page.route('**/api/plugins/project', (route) => {
      const { on } = route.request().postDataJSON() as { on: boolean | null }
      return route.fulfill({ json: { set: on, problems: [] } })
    })
    const select = dialog.getByRole('button', { name: /^Project/ })
    return { dialog, select, at: (test: string) => dialog.getByTestId(test).filter({ visible: true }) }
  }

  for (const size of [NARROW, PHONE, DESKTOP]) {
    test(`the names of the agents stay whole: ${size.width}px wide`, async ({ page }) => {
      const each = [states('on', 'on', 'off', 'on'), states('off', 'off', 'on', 'off')]
      const plugins = each.map((agents, i) => installed(`one-${i}`, { agents }))
      const { dialog, select } = await openProject(page, size, { ...shown, plugins })
      const switches = dialog.getByTestId('plugin-agent').locator('button')
      await expect(switches).toHaveCount(8)
      await expect(switches.filter({ hasText: 'weichung' })).toHaveCount(2)
      expect(await brokenIn(switches.locator('[data-label]'))).toEqual([])
      const widths = (await boxesOf(switches)).map((box) => box.width)
      expectSame(widths)
      if (size === DESKTOP) expect(widths[0]).toBeCloseTo(110, 0)
      else expect(widths[0]).toBeGreaterThanOrEqual(112)
      await expectNoSideways(dialog)

      await select.click()
      await dialog.getByRole('option', { name: 'alweice-hub' }).click()
      const kinds = dialog.getByTestId('plugin-kind').locator('button')
      await expect(kinds).toHaveCount(6)
      // On and set, a name is at its widest.
      const agy = kinds.filter({ hasText: 'Antigravity CLI' })
      for (const one of await agy.all()) await one.click()
      await agy.first().click()
      await agy.last().click()
      expect(await brokenIn(kinds.locator('[data-label]'))).toEqual([])
      await expectNoSideways(dialog)
    })
  }

  test('the marketplace and the version stay in one line, and a long name of an agent whole', async ({ page }) => {
    const { at } = await openProject(page, DESKTOP, {
      ...shown,
      agents: accounts.map((one) => (one.id === 'A3' ? { ...one, name: 'Antigravity' } : one)),
      marketplaces: [{ ...list.marketplaces[0]!, name: 'qa-agent-skills' }],
      plugins: [installed('jira', { version: '1.13.0', agents: states('on', 'on', 'on', 'on') })],
    })
    // The scrollbar of a longer list, which a headless browser does not show.
    await at('plugin-manager').evaluate((el) => (el.style.paddingRight = '7px'))
    const facts = at('plugin-facts')
    await expect(facts).toHaveText('qa-agent-skills · 1.13.0')
    const lineHeight = await facts.evaluate((el) => parseFloat(getComputedStyle(el).lineHeight))
    expect((await boxOf(facts)).height).toBeCloseTo(lineHeight, 0)
    const names = at('plugin-agent').locator('[data-label]')
    await expect(names.filter({ hasText: 'Antigravity' })).toHaveCount(1)
    expect(await brokenIn(names)).toEqual([])
  })

  for (const size of [NARROW, DESKTOP]) {
    test(`everything fits and can be pressed: ${size.width}px wide`, async ({ page }) => {
      const { dialog, select, at } = await openProject(page, size)
      await select.click()
      const options = dialog.getByTestId('plugins-project').getByRole('listbox')
      await expect(options).toBeVisible()
      const [content, width] = await options.evaluate((el) => [el.scrollWidth, el.clientWidth])
      expect(content).toBeLessThanOrEqual(width!)
      await options.getByRole('option').nth(2).click()
      await expectNoSideways(dialog)
      await select.click()
      await options.getByRole('option', { name: 'alweice-hub' }).click()
      await expect(at('project-switches')).toHaveCount(4)
      await expectNoSideways(dialog)

      // Before anything scrolls, which closes it.
      const problems = dialog.getByRole('button', { name: 'Problems in this project' })
      await problems.click()
      const panel = dialog.getByRole('group', { name: 'Problems in this project' })
      await expect(panel).toBeVisible()
      const box = await boxOf(panel)
      expect(box.x).toBeGreaterThanOrEqual(0)
      expect(box.x + box.width).toBeLessThanOrEqual(size.width)
      expect(box.y + box.height).toBeLessThanOrEqual(size.height)
      await problems.click()
      await expect(panel).toBeHidden()

      const switches = dialog.getByTestId('plugin-kind').locator('button')
      await expect(switches).toHaveCount(9)
      const boxes = await boxesOf(switches)
      expectSame(boxes.map((box) => box.width))
      for (const box of boxes) expect(box.height).toBeGreaterThanOrEqual(32)
      for (const i of [0, 1, 2]) expectSame([0, 3, 6].map((row) => boxes[row + i]!.x))
      expect(await brokenIn(switches.locator('[data-label]'))).toEqual([])
      const usable = dialog.locator('[data-test=plugin-kind] button:not([aria-disabled])')
      await expect(usable).toHaveCount(8)
      for (const one of await usable.all()) await one.click({ trial: true })
      for (const test of ['info-tip', 'plugin-use-default']) {
        for (const one of await at(test).all()) await one.click({ trial: true })
      }

      await at('plugins-tab-outside').click()
      await expect(at('outside-plugin')).toHaveCount(4)
      await expectNoSideways(dialog)
      await at('plugin-move').click()
      await expect(at('plugin-cancel-move')).toBeFocused()
      await at('plugin-confirm-move').click({ trial: true })
      await expectNoSideways(dialog)
    })

    test(`the keyboard does everything: ${size.width}px wide`, async ({ page }) => {
      const { dialog, select } = await openProject(page, size)
      async function tabTo(el: Locator) {
        for (let i = 0; i < 30; i++) {
          await page.keyboard.press('Tab')
          if (await el.evaluate((e) => e === document.activeElement)) break
        }
        await expect(el).toBeFocused()
        await expect(el).toBeInViewport({ ratio: 1 })
      }
      await dialog.getByTestId('marketplaces-button').focus()
      await tabTo(select)
      for (const key of ['Enter', 'ArrowDown', 'Enter']) await page.keyboard.press(key)
      await expect(select).toBeFocused()
      await expect(select).toContainText('alweice-hub')

      const problems = dialog.getByRole('button', { name: 'Problems in this project' })
      const panel = dialog.getByRole('group', { name: 'Problems in this project' })
      await tabTo(problems)
      await page.keyboard.press('Enter')
      await expect(panel).toBeVisible()
      await page.keyboard.press('Escape')
      await expect(panel).toBeHidden()
      await expect(problems).toBeFocused()

      const row = dialog.getByTestId('project-switches').first()
      const claude = row.getByRole('switch', { name: 'Claude Code, set for this project' })
      await tabTo(claude)
      await page.keyboard.press('Space')
      await expect(claude).toHaveAttribute('aria-checked', 'true')
      await expect(claude).toBeFocused()
      await tabTo(row.getByTestId('plugin-use-default'))
      await page.keyboard.press('Enter')
      await expect(row.getByTestId('plugin-use-default')).toBeHidden()
      await expect(row).toBeFocused()

      // The accounts are not alike: a press turns it on.
      const mixed = dialog.getByTestId('project-switches').nth(1).locator('[data-kind=claude] button')
      await tabTo(mixed)
      await page.keyboard.press('Space')
      await expect(mixed).toHaveAttribute('aria-checked', 'true')
      await expect(mixed).toBeFocused()
      await expectNoSideways(dialog)
    })
  }
})
