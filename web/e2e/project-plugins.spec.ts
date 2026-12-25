import type { Locator, Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  callsIn,
  expect,
  freshLog,
  removeAgents,
  signIn,
  test,
  work,
  writeScript,
} from './helpers'

// The plugins of a conversation's project (PRD-54), from `/plugins` to the conversation restarted
// by the core's script driver (see helpers.ts), and how the dialog lies on a narrow screen. What it
// lists is given to the page in place of the core's answers (`page.route`): nothing is installed
// and no agent is asked. The test leaves without its agent and with the script empty.
const AGENT = 'e2e project plugins'
const ID = '00000054-aaaa-4aaa-8aaa-aaaaaaaaaaaa'
const TITLE = 'Project plugins talk'

const long = (word: string) => Array(12).fill(word).join('-')
const longText = `${long('unbroken')} ${'Reads tickets and writes them. '.repeat(200)}`
const plugin = (name: string, over: Record<string, unknown> = {}) => ({
  name,
  description: `What ${name} does`,
  version: '1.12.1',
  skills: 5,
  mcpServers: 1,
  claudeOnlyText: false,
  default: 'on',
  blocked: null,
  ...over,
})
const plugins = [
  plugin('jira'),
  plugin(long('installed'), { description: longText, version: long('1.0.0'), default: 'off' }),
  plugin(long('blocked'), { blocked: 'unknown' }),
]

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

/** Neither the page nor any of `boxes` can be scrolled sideways. */
async function expectToFit(page: Page, ...boxes: Locator[]) {
  for (const box of [page.locator('html'), ...boxes]) {
    await expect
      .poll(() => box.evaluate((el) => el.scrollWidth - el.clientWidth))
      .toBeLessThanOrEqual(0)
  }
}

test('/plugins changes a plugin for the project and restarts the conversation', async ({ page }) => {
  const log = freshLog('project-plugins')
  writeScript({
    log,
    existing: [{ agentSessionId: ID, title: TITLE, updatedAt: 1765000000 }],
    history: {
      [ID]: {
        items: [
          { type: 'user', text: 'A question' },
          { type: 'assistant', text: 'An old answer', messageId: 'h1' },
        ],
        title: TITLE,
        updatedAt: 1765000000,
      },
    },
    // Long enough to see that it is being restarted.
    live: {
      start: {
        delayMs: 500,
        // What every start is in, whatever was chosen before.
        modes: [
          { id: 'auto', name: 'Auto' },
          { id: 'plan', name: 'Plan' },
        ],
        mode: 'auto',
      },
    },
  })
  const starts = () => callsIn(log).filter((c) => c.call === 'start').map((c) => c.resume)

  // As the core: a conversation runs with what was set when it was started last.
  const set: Record<string, boolean | null> = { [long('blocked')]: true }
  let startedWith = JSON.stringify(set)
  let started = 1
  const restart = () => {
    if (starts().length > started) {
      started = starts().length
      startedWith = JSON.stringify(set)
    }
    return JSON.stringify(set) !== startedWith
  }
  await page.route('**/api/plugins/sessions/**', async (route) => {
    const request = route.request()
    if (request.method() === 'PUT') {
      const name = decodeURIComponent(new URL(request.url()).pathname.split('/').at(-1)!)
      set[name] = (request.postDataJSON() as { on: boolean | null }).on
      return route.fulfill({ json: { set: set[name], restart: restart() } })
    }
    return route.fulfill({
      json: {
        project: { name: long('project'), root: work },
        projectError: null,
        agent: { id: 'A', name: AGENT, available: true, reason: null, error: `${long('path')} failed` },
        plugins: plugins.map((p) => ({ ...p, set: set[p.name] ?? null })),
        restart: restart(),
      },
    })
  })

  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await addExisting(page, TITLE)
  const input = page.getByTestId('chat-input')
  const answer = page.getByTestId('content').getByText('An old answer')
  await page.getByTestId('resume').click()
  await expect(input).toBeVisible()
  await expect(answer).toBeVisible()
  expect(starts()).toEqual([ID])
  const mode = page.getByTestId('mode-menu').getByRole('button')
  await expect(mode).toContainText('Auto')
  await mode.click()
  await page.getByRole('option', { name: 'Plan' }).click()
  await expect(mode).toContainText('Plan')

  const dialog = page.getByRole('dialog', { name: 'Project plugins' })
  const button = dialog.getByTestId('restart-conversation')
  await input.fill('/plugins jira')
  await input.press('Enter')
  await expect(dialog.getByTestId('project-plugin')).toHaveCount(1)
  await expect(input).toHaveValue('')
  const jira = dialog.getByRole('switch', { name: 'jira' })
  await expect(jira).toBeChecked()
  await expect(button).toHaveCount(0)
  await jira.click()
  await expect(jira).not.toBeChecked()
  await expect(dialog.getByTestId('plugin-setting')).toHaveText('Set for this project')

  await button.click()
  await expect(button).toHaveText('Restarting…')
  await expect(button).toHaveCount(0)
  await expect(dialog.getByRole('button', { name: 'Close' })).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
  await expect(input).toBeFocused()
  await expect(answer).toBeVisible()
  await expect(mode).toContainText('Plan')
  expect(starts()).toEqual([ID, ID])
  expect(callsIn(log).filter((c) => c.call === 'set_mode')).toHaveLength(2)
  expect(callsIn(log).filter((c) => c.call === 'prompt')).toEqual([])

  await page.setViewportSize({ width: 320, height: 640 })
  await input.fill('/plugins')
  await input.press('Enter')
  await expect(dialog.getByTestId('project-plugin')).toHaveCount(3)
  await dialog.getByRole('switch', { name: long('installed') }).click()
  await expect(button).toBeEnabled()
  const list = dialog.locator('.overflow-y-auto').first()
  const row = dialog.getByRole('listitem', { name: long('installed') })
  const more = row.getByTestId('plugin-more')
  await expectToFit(page, dialog, list, dialog.locator('footer'))

  // Nothing lies over any of them: a click would land on it.
  const controls = [
    dialog.getByRole('button', { name: 'Close' }),
    dialog.getByTestId('plugin-search'),
    jira,
    dialog.getByRole('switch', { name: long('installed') }),
    ...(await dialog.getByTestId('plugin-use-default').all()),
    more,
    button,
  ]
  expect(controls).toHaveLength(9)
  for (const control of controls) await control.click({ trial: true })
  await more.click()
  await expect(more).toHaveText('Show less')
  await expectToFit(page, dialog, list)

  // A long reason leaves room for the list and the button.
  const why = `${long('reason')} ${'It did not stop. '.repeat(60)}`
  await page.route('**/api/sessions/*/end', (route) =>
    route.fulfill({ status: 502, json: { error: { code: 'AGENT_FAILED', message: why } } }),
  )
  await button.click()
  await expect(dialog.getByTestId('restart-error')).toContainText("Couldn't restart: reason-")
  await expectToFit(page, dialog, list, dialog.locator('footer'))
  await button.click({ trial: true })
  await jira.click({ trial: true })
  expect(starts()).toEqual([ID, ID])
})
