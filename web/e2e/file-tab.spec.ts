import { rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { coreUrl, expect, signIn, test, work } from './helpers'

// A file's tab against a real core watching a real disk (PRD-37 acceptance 19): the file written
// again shows its new content within a second, with nothing pressed.
const FILE = join(work, 'file-tab-e2e.txt')

test.afterEach(() => {
  rmSync(FILE, { force: true })
})

test('a file changed on disk shows its new content within a second', async ({ page }) => {
  writeFileSync(FILE, 'first version\n')
  await signIn(page)
  const res = await page.request.post('/api/files/link', {
    data: { machine: 'local', path: FILE },
    headers: { Origin: coreUrl, 'Content-Type': 'application/json' },
  })
  expect(res.ok(), `${res.status()} ${await res.text()}`).toBe(true)
  const { code } = (await res.json()) as { code: string }
  await page.goto(`/files/${code}`)
  const editor = page.getByTestId('text-editor').locator('.cm-content')
  await expect(editor).toHaveText('first version')

  writeFileSync(FILE, 'second version\n')
  await expect(editor).toHaveText('second version', { timeout: 1000 })
})
