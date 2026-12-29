import { existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Locator, Page } from '@playwright/test'
import {
  addAgent,
  callsIn,
  expect,
  freshLog,
  removeAgents,
  signIn,
  startConversation,
  test,
  work,
  writeScript,
} from './helpers'

// Files really dragged from the file list into a message (PRD-70), with a real browser and a real
// core. The rest is in tests/add-files.test.ts.
const AGENT = 'e2e drag files'

let folder = ''

test.beforeEach(async ({ page }, info) => {
  folder = join(work, `drag-${info.testId}`)
  rmSync(folder, { recursive: true, force: true })
  mkdirSync(folder, { recursive: true })
  await page.setViewportSize({ width: 1280, height: 800 })
})

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
  rmSync(folder, { recursive: true, force: true })
})

async function drawn(page: Page): Promise<Buffer> {
  const url = await page.evaluate(() => {
    const canvas = document.createElement('canvas')
    canvas.width = canvas.height = 40
    return canvas.toDataURL('image/png')
  })
  return Buffer.from(url.slice(url.indexOf(',') + 1), 'base64')
}

test('a file and a picture dragged into a message are sent, and stay where they are (V10)', async ({
  page,
}) => {
  const steps = [
    { type: 'text', data: { messageId: 'm1', delta: 'Seen.' } },
    { type: 'turn_ended', data: { reason: 'done' } },
  ]
  const log = freshLog('drag-files')
  writeScript({ log, live: { prompts: [{ steps }, { steps }] } })
  await signIn(page)
  const file = join(folder, 'log [v2].txt')
  const picture = join(folder, 'shot.png')
  writeFileSync(file, 'x')
  writeFileSync(picture, await drawn(page))
  await addAgent(page, '~/.claude-e2e', AGENT)
  await startConversation(page, folder, 'Hello')
  const content = page.getByTestId('content')
  await expect(content.getByText('Seen.')).toBeVisible()

  await page.getByTestId('files-button').click()
  const row = (name: string) => page.getByTestId('tree-row').filter({ hasText: name })
  const input = page.getByTestId('chat-input')
  await input.fill('Why?')
  const middleOf = async (at: Locator) => {
    const box = (await at.boundingBox())!
    return [box.x + box.width / 2, box.y + box.height / 2] as const
  }
  for (const name of ['log [v2].txt', 'shot.png']) {
    await expect(row(name)).toBeVisible()
    await page.mouse.move(...(await middleOf(row(name))))
    await page.mouse.down()
    await page.mouse.move(...(await middleOf(content)), { steps: 5 })
    await expect(page.getByTestId('drop-pictures')).toHaveText('Drop files here')
    await page.mouse.up()
    await expect(page.getByTestId('drop-pictures')).toHaveCount(0)
  }
  await expect(page.getByTestId('composer-file')).toHaveText('log [v2].txt')
  await expect(page.getByTestId('composer-picture')).toHaveAttribute('data-state', 'ready')
  await expect(input).toBeFocused()
  await expect(input).toHaveValue('Why?')
  await input.press('Enter')
  await expect(page.getByTestId('composer-file')).toHaveCount(0)

  const seen = async () => {
    await expect(content.getByTestId('message-file')).toHaveText('log [v2].txt')
    await expect(content.getByTestId('sent-picture')).toHaveAttribute('data-state', 'shown')
    await expect(content.getByText('Why?', { exact: true })).toBeVisible()
    await expect(content.getByText('[File:')).toHaveCount(0)
  }
  await seen()
  await page.reload()
  await seen()
  const sent = callsIn(log).filter((c) => c.call === 'prompt')
  expect(sent.at(-1)!.text).toContain(`Why?\n\n[File: ${file}]\n\n[Picture above, saved at: `)
  expect([existsSync(file), existsSync(picture)]).toEqual([true, true])
})
