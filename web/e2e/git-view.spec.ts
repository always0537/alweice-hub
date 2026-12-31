import { execFileSync } from 'node:child_process'
import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Page } from '@playwright/test'
import {
  addAgent,
  expect,
  freshLog,
  removeAgents,
  rowsOf,
  sidebarOf,
  signIn,
  startConversation,
  test,
  work,
  writeScript,
} from './helpers'

const AGENT = 'e2e git'
const REPO = join(work, 'git-view-e2e')
const FILE = join(REPO, 'login.ts')
const FIRST_READ_MS = 30_000
const git = (...args: string[]) => execFileSync('git', ['-C', REPO, ...args], { stdio: 'pipe' })

test.beforeEach(() => {
  mkdirSync(REPO, { recursive: true })
  git('init', '-q', '-b', 'main')
  git('config', 'user.name', 'Me')
  git('config', 'user.email', 'me@example.com')
  git('config', 'commit.gpgsign', 'false')
  git('config', 'core.autocrlf', 'false')
  writeFileSync(FILE, 'open()\n')
  git('add', 'login.ts')
  git('commit', '-q', '-m', 'Add the login')
})
test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
  rmSync(REPO, { recursive: true, force: true })
})

function countGitRequests(page: Page): () => number {
  let running = 0
  const isGit = (url: string) => new URL(url).pathname.startsWith('/api/git/')
  page.on('request', (r) => {
    if (isGit(r.url())) running++
  })
  for (const over of ['requestfinished', 'requestfailed'] as const) {
    page.on(over, (r) => {
      if (isGit(r.url())) running--
    })
  }
  return () => running
}

test('a change to git shows in the side panel and in the diff, and goes once committed', async ({
  page,
}) => {
  writeScript({
    log: freshLog('git-view'),
    live: { prompts: [{ steps: [{ type: 'turn_ended', data: { reason: 'done' } }] }] },
  })
  test.setTimeout(90_000)
  const gitRequests = countGitRequests(page)
  await page.setViewportSize({ width: 1280, height: 800 })
  writeFileSync(FILE, 'open()\nwait(10)\n')
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await startConversation(page, REPO, 'hello')
  await expect(rowsOf(page)).toHaveCount(1)

  await sidebarOf(page).getByTestId('session-git').click({ timeout: FIRST_READ_MS })
  const view = page.getByTestId('git-view')
  const row = view.getByTestId('git-file')
  await expect(row).toHaveAccessibleName(/^Modified, .*login\.ts, 1 lines added, 0 removed$/, {
    timeout: FIRST_READ_MS,
  })
  await row.click()
  const diff = page.getByTestId('diff-tab')
  await expect(diff.getByTestId('diff-body')).toContainText('+wait(10)', {
    timeout: FIRST_READ_MS,
  })

  writeFileSync(FILE, 'open()\nwait(30)\nclose()\n')
  await expect(diff.getByTestId('diff-body')).toContainText('+wait(30)', { timeout: 5000 })
  await expect(view.getByTestId('git-file-stat')).toHaveText('+2', { timeout: 5000 })

  git('commit', '-q', '-a', '-m', 'Wait longer')
  await expect(diff.getByTestId('diff-message')).toHaveText(
    'No uncommitted changes in this file.',
    { timeout: 5000 },
  )
  await expect(view.locator('[data-group=uncommitted]')).toHaveCount(0, { timeout: 5000 })

  await page.locator('[data-test=right-view][data-view=files]').click()
  await page.getByTestId('tab').filter({ hasText: 'login.ts' }).click({ button: 'middle' })
  await expect(diff).toHaveCount(0)
  await expect.poll(gitRequests, { timeout: FIRST_READ_MS }).toBe(0)
})
