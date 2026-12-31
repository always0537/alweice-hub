import type { Page } from '@playwright/test'
import { expect, expectOk, signIn, test, work } from './helpers'

interface Shell {
  id: string
  colored(text: string, code: string): string
  tellSize: string
}
const SHELL_STARTS_MS = 20_000

type Size = { cols: number; rows: number }

async function shellOf(page: Page): Promise<Shell> {
  const res = await page.request.get('/api/terminals/options')
  await expectOk(res, 'GET /api/terminals/options')
  const { shells } = (await res.json()) as { shells: { id: string }[] }
  const { id } = shells[0]!
  if (id === 'powershell') {
    return {
      id,
      colored: (text, code) => `echo "$([char]27)[${code}m${text}$([char]27)[0m"`,
      tellSize: 'echo "size: $([Console]::WindowHeight) $([Console]::WindowWidth)"',
    }
  }
  return {
    id,
    colored: (text, code) => `printf '\\033[${code}m${text}\\033[0m\\n'`,
    tellSize: 'echo "size: $(stty size)"',
  }
}

async function startTerminal(page: Page, shell: Shell): Promise<string> {
  const res = await page.request.post('/api/terminals', { data: { shell: shell.id, cwd: work } })
  await expectOk(res, 'POST /api/terminals')
  return ((await res.json()) as { id: string }).id
}

function followSockets(page: Page) {
  const sent: string[] = []
  const sizes = new Map<string, Size>()
  page.on('websocket', (socket) => {
    const id = /\/api\/terminals\/([^/]+)\/socket/.exec(socket.url())?.[1]
    if (id === undefined) return
    socket.on('framesent', ({ payload }) => sent.push(String(payload)))
    socket.on('framereceived', ({ payload }) => {
      if (typeof payload !== 'string') return
      const message = JSON.parse(payload) as { type: string } & Size
      if (message.type === 'screen') sizes.set(id, { cols: message.cols, rows: message.rows })
    })
  })
  return {
    sizeOf: (id: string) => sizes.get(id) ?? { cols: 0, rows: 0 },
    inputs: () => sent.filter((text) => text.includes('"type":"input"')),
    forget: () => sent.splice(0),
  }
}

test('a terminal is used in a tab, loaded again, left and split', async ({ page }) => {
  test.slow()
  await signIn(page)
  const shell = await shellOf(page)
  const sockets = followSockets(page)
  const [first, second] = [await startTerminal(page, shell), await startTerminal(page, shell)]

  const panel = page.getByTestId('terminal-panel').first()
  const lineOf = (start: string) =>
    panel.locator('.xterm-rows > div').filter({ hasText: new RegExp(`^${start}`) })
  const run = async (command: string) => {
    await expect(panel.getByRole('textbox')).toBeEditable()
    await panel.locator('.xterm-screen').click()
    await page.keyboard.type(command)
    await page.keyboard.press('Enter')
  }
  const looks = async () => {
    const style = (text: string) =>
      lineOf(text).locator('span').first().evaluate((el) => {
        const range = document.createRange()
        range.selectNodeContents(el)
        const { color, fontFamily } = getComputedStyle(el)
        return { text: el.textContent, color, fontFamily, width: range.getBoundingClientRect().width }
      })
    return { green: await style('iiii'), orange: await style('WWWW'), chinese: await style('中文') }
  }

  try {
    await page.goto(`/terminals/${first}`)
    await run(shell.colored('iiii', '32'))
    await run(shell.colored('WWWW', '38;2;255;136;0'))
    await run(shell.colored('中文', '31'))
    await expect(lineOf('中文')).toBeVisible({ timeout: SHELL_STARTS_MS })
    const before = await looks()
    expect(before.green.color).not.toBe(before.orange.color)
    expect(before.orange.color).toBe('rgb(255, 136, 0)')
    expect(before.green.fontFamily).toContain('JetBrains Mono')
    expect(before.green.width).toBeCloseTo(before.orange.width, 0)
    expect(before.chinese.width).toBeCloseTo(before.orange.width, 0)
    await expect(panel.locator('.scrollbar.vertical > .slider')).not.toHaveCSS(
      'background-color',
      'rgba(0, 0, 0, 0)',
    )

    sockets.forget()
    await page.reload()
    await expect(lineOf('中文')).toBeVisible()
    expect(await looks()).toEqual(before)
    expect(sockets.inputs()).toEqual([])

    await page.goto(`/terminals/${second}`)
    const tabs = page.getByTestId('tab')
    await expect(tabs).toHaveCount(2)
    await tabs.first().click()
    await expect(lineOf('中文')).toBeVisible()
    const whole = sockets.sizeOf(first)
    const shownSize = async () => {
      const { width = 0 } = (await panel.boundingBox()) ?? {}
      const { width: drawn = 0 } = (await panel.locator('.xterm-screen').boundingBox()) ?? {}
      expect(width - drawn).toBeLessThan(50)
      const { cols, rows } = sockets.sizeOf(first)
      await expect(panel.locator('.xterm-rows > div')).toHaveCount(rows)
      return `size: ${rows} ${cols}`
    }
    await run(shell.tellSize)
    await expect(lineOf(await shownSize())).toBeVisible()

    const { width, height } = (await panel.boundingBox())!
    await tabs.last().dragTo(panel, { targetPosition: { x: width * 0.9, y: height / 2 } })
    await expect(page.getByTestId('terminal-panel')).toHaveCount(2)
    await expect.poll(() => sockets.sizeOf(first).cols).toBeLessThan(whole.cols * 0.6)
    await run(shell.tellSize)
    await expect(lineOf(await shownSize())).toBeVisible()
  } finally {
    for (const id of [first, second]) {
      await page.request.delete(`/api/terminals/${id}?force=1`, {
        headers: { 'Content-Type': 'application/json' },
      })
    }
  }
})
