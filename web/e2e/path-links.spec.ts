import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Route } from '@playwright/test'
import { addAgent, addExisting, expect, freshLog, removeAgents, signIn, test, work, writeScript } from './helpers'

// Paths in a conversation that exist on its machine become links and Open file buttons (PRD-37
// C7), against the core's script driver (see helpers.ts). What jsdom cannot tell: nothing moves
// while they are checked. Each test leaves without its agent, its files and with the script empty.
const AGENT = 'e2e path links'
const DIR = join(work, 'pl-e2e')

const S_OLD = '99999999-9999-4999-8999-999999999998'

const edit = (toolCallId: string, path: string) => ({
  type: 'tool',
  title: `Edit ${path}`,
  ok: true,
  toolCallId,
  kind: 'edit',
  target: path,
  input: null,
  output: null,
  diff: { path, oldText: 'one\n', newText: 'one\ntwo\n' },
  truncated: false,
})

const history = {
  items: [
    { type: 'user', text: 'Change the files' },
    edit('t1', 'pl-e2e/a.txt'),
    edit('t2', 'pl-e2e/gone.txt'),
    {
      type: 'assistant',
      text: 'Look at `pl-e2e/a.txt:2` and `pl-e2e/` and `nope/missing.txt`.',
      messageId: 'h1',
    },
  ],
  title: 'Path links',
  updatedAt: Math.floor(Date.now() / 1000) + 3600,
}

test.afterEach(async () => {
  rmSync(DIR, { recursive: true, force: true })
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

test('paths are checked without moving anything, and open', async ({ page }) => {
  mkdirSync(DIR, { recursive: true })
  writeFileSync(join(DIR, 'a.txt'), 'one\ntwo\n')
  writeScript({
    log: freshLog('path-links'),
    existing: [{ agentSessionId: S_OLD, title: history.title, updatedAt: history.updatedAt }],
    history: { [S_OLD]: history },
  })
  // The checks wait until the heights before them are measured.
  const held: Route[] = []
  let release = false
  await page.route('**/api/files/stat', (r) => (release ? r.continue() : void held.push(r)))

  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await addExisting(page, history.title)

  const answer = page.getByTestId('item').filter({ hasText: 'Look at' })
  const rows = page.getByTestId('changed-file')
  const row = (name: string) => rows.filter({ hasText: name })
  await expect(answer).toBeVisible()
  await expect(rows).toHaveCount(2)
  await expect.poll(() => held.length).toBeGreaterThan(0)
  const height = (l: ReturnType<typeof page.getByTestId>) =>
    l.evaluate((el) => el.getBoundingClientRect().height)
  const heights = async () => [
    await height(answer),
    await height(row('a.txt')),
    await height(row('gone.txt')),
  ]
  const before = await heights()

  release = true
  for (const r of held.splice(0)) await r.continue()

  await expect(page.locator('code.path-link')).toHaveCount(2)
  await expect(row('a.txt').getByTestId('changed-file-open')).not.toHaveClass(/\binvisible\b/)
  await expect(row('gone.txt').getByTestId('changed-file-open')).toHaveClass(/\binvisible\b/)
  expect(await heights()).toEqual(before)

  await page.locator('code.path-link', { hasText: 'pl-e2e/a.txt:2' }).click()
  await expect(page).toHaveURL(/\/files\/[^/?]+\?line=2$/)
})
