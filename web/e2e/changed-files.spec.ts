import { expect, test, type Page } from '@playwright/test'
import { addAgent, addExisting, freshLog, removeAgentsVia, signIn, writeScript } from './helpers'

// The card of the files a turn changed (PRD-11), against the core's script driver (see
// helpers.ts). Each test leaves without its agent and with the script empty.
const AGENT = 'e2e changed files'

const S_OLD = '99999999-9999-4999-8999-999999999999'

// Items of a history.
const tool = (
  toolCallId: string,
  kind: string,
  target: string,
  ok: boolean | null,
  diff: { path: string; oldText: string | null; newText: string } | null,
  output: string | null = null,
) => ({
  type: 'tool',
  title: `${kind === 'execute' ? 'Run' : kind === 'write' ? 'Write' : 'Edit'} ${target}`,
  ok,
  toolCallId,
  kind,
  target,
  input: diff ? null : `{\n  "target": "${target}"\n}`,
  output,
  diff,
  truncated: false,
})

// a.rs: +1 −1, then +2 −1; b.rs, a new file: +2 (worked out with diffRows' own diff).
const history = {
  items: [
    { type: 'user', text: 'Change some files' },
    tool('t1', 'edit', 'a.rs', true, { path: 'a.rs', oldText: 'old\n', newText: 'new\n' }),
    tool('t2', 'write', 'b.rs', true, { path: 'b.rs', oldText: null, newText: 'a\nb\n' }),
    tool('t3', 'edit', 'c.rs', false, { path: 'c.rs', oldText: 'x\n', newText: 'y\n' }, 'old_string not found'),
    tool('t4', 'edit', 'd.rs', null, { path: 'd.rs', oldText: 'x\n', newText: 'y\n' }),
    tool('t5', 'edit', 'a.rs', true, { path: 'a.rs', oldText: 'new\n', newText: 'newer\nmore\n' }),
    tool('t6', 'execute', 'ls', true, null, 'a.rs\nb.rs'),
    { type: 'assistant', text: 'Changed them.', messageId: 'h1' },
  ],
  title: 'Changed files',
  updatedAt: Math.floor(Date.now() / 1000) + 3600,
}

test.afterEach(async ({ page }) => {
  writeScript({})
  await removeAgentsVia(page.request, (name) => name === AGENT)
})

const contentOf = (page: Page) => page.getByTestId('content')

test('a turn lists the files it changed', async ({ page }) => {
  writeScript({
    log: freshLog('changed-files'),
    existing: [{ agentSessionId: S_OLD, title: history.title, updatedAt: history.updatedAt }],
    history: { [S_OLD]: history },
  })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await addExisting(page, history.title)
  await expect(page.getByTestId('resume')).toBeVisible()

  // Folded: the card is there, after the answer, the last thing of the turn.
  const turn = contentOf(page).getByTestId('turn')
  await expect(turn).toHaveAttribute('data-folded', 'true')
  const card = turn.getByTestId('changed-files')
  await expect(card).toBeVisible()
  const lastIsCard = () =>
    turn.evaluate((t) => (t.querySelector('ol')!.lastElementChild as HTMLElement).dataset.test)
  expect(await lastIsCard()).toBe('changed-files')
  await expect(card.getByTestId('changed-files-title')).toHaveText(/^2 files\s*\+5\s*−2$/)
  await expect(card.getByTestId('changed-files-title').getByRole('img')).toHaveAttribute(
    'aria-label',
    '5 lines added, 2 removed',
  )

  // a.rs before b.rs; the failed edit and the one without a result are not there.
  const rows = card.getByTestId('changed-file')
  await expect(rows.getByTestId('changed-file-path')).toHaveText(['a.rs', 'b.rs'])
  await expect(rows.nth(0).getByTestId('changed-file-stat')).toHaveText(/^\+3\s*−2$/)
  await expect(rows.nth(1).getByTestId('changed-file-stat')).toHaveText('+2')
  await expect(card).not.toContainText('c.rs')
  await expect(card).not.toContainText('d.rs')

  // a.rs opens to its two diffs, in order, and closes again.
  const a = rows.nth(0).getByRole('button')
  await expect(a).toHaveAttribute('aria-expanded', 'false')
  await a.click()
  await expect(a).toHaveAttribute('aria-expanded', 'true')
  const body = rows.nth(0).getByTestId('changed-file-body')
  await expect(body.locator('pre')).toHaveCount(2)
  await expect(body.locator('[data-row]')).toHaveText(['−old', '+new', '−new', '+newer', '+more'])
  await a.click()
  await expect(rows.nth(0).getByTestId('changed-file-body')).toHaveCount(0)

  // Open and folded again, the card stays last.
  const summary = turn.getByTestId('turn-summary')
  await summary.click()
  await expect(turn).toHaveAttribute('data-folded', 'false')
  await expect(card).toBeVisible()
  expect(await lastIsCard()).toBe('changed-files')
  await summary.click()
  await expect(turn).toHaveAttribute('data-folded', 'true')
  await expect(card).toBeVisible()
  expect(await lastIsCard()).toBe('changed-files')
})
