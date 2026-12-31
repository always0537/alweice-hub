import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Locator, Page } from '@playwright/test'
import {
  addAgent,
  expect,
  home,
  openSettings,
  removeAgents,
  sidebarOf,
  signIn,
  test,
} from './helpers'

const FIRST = 'first'
const LONG = 'the agent with a name of forty letters .'
const FILES = ['.claude', '.claude-e2e'].map((folder) => join(home, folder, 'CLAUDE.md'))

const words = '結論必須是能自己驗證真假的具體陳述，做不到就明說是推測，不要用無法判定的說法充當結論。'
let count = 0
const line = (repeat = 1) => `第 ${++count} 條：${words.repeat(repeat)}`
const section = (n: number) => [
  `## 第 ${++count} 條：說明 ${n}`,
  '',
  ...Array.from({ length: 6 }, (_, i) => `- ${line(1 + (i % 3))}`),
  '',
  line(6),
  '',
  line(),
  line(),
  line(),
  '',
  '```',
  ...Array.from({ length: 8 }, () => `第 ${++count} 條`),
  '```',
  '',
]
const TEXT = ['# 規則', '', ...Array.from({ length: 6 }, (_, n) => section(n)).flat()].join('\r\n')

test.beforeEach(() => {
  for (const file of FILES) {
    mkdirSync(join(file, '..'), { recursive: true })
    writeFileSync(file, TEXT)
  }
})
test.afterEach(async () => {
  await removeAgents((name) => name === FIRST || name === LONG)
  for (const file of FILES) rmSync(file, { force: true })
})

async function start(page: Page) {
  await signIn(page)
  await addAgent(page, '', FIRST)
  await addAgent(page, join(home, '.claude-e2e'), LONG)
  const dialog = await openSettings(page, 'systemPrompt')
  await expect(dialog.getByTestId('prompt-reader')).toContainText('第 1 條')
  return dialog
}

type View = 'read' | 'edit'
const see = (dialog: Locator, view: View) => dialog.getByTestId(`prompt-view-${view}`).click()

test('what is not saved is there after a reload, and is saved as the file was (V33)', async ({ page }) => {
  let dialog = await start(page)
  await see(dialog, 'edit')
  await page.keyboard.press('Control+Home')
  await page.keyboard.type('typed\n')
  await expect(dialog.getByTestId('prompt-dirty')).toHaveCount(1)
  await page.reload()
  await expect(sidebarOf(page)).toBeVisible()
  dialog = await openSettings(page, 'systemPrompt')
  await expect(dialog.getByTestId('prompt-status')).toHaveText('Not saved yet')
  await expect(dialog.getByTestId('prompt-reader')).toContainText('typed')
  expect(readFileSync(FILES[0]!, 'utf8')).toBe(TEXT)
  await dialog.getByTestId('prompt-save').click()
  await expect(dialog.getByTestId('prompt-status')).toHaveText('Saved. New conversations use it. In an open one, type /reload.')
  expect(readFileSync(FILES[0]!, 'utf8')).toBe(`typed\r\n${TEXT}`)
  await expect(dialog.getByTestId('prompt-dirty')).toHaveCount(0)
})
