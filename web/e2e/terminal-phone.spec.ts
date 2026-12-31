import type { Locator } from '@playwright/test'
import { expect, expectOk, signIn, test, work } from './helpers'

const SMALLEST_PX = 40
const SHELL_STARTS_MS = 20_000
const PHONE = { width: 320, height: 640 }

test.use({ hasTouch: true, isMobile: true })

const boxOf = async (l: Locator) => (await l.boundingBox())!

test('a terminal is used on a small phone', async ({ page }) => {
  test.slow()
  await signIn(page)
  await page.setViewportSize(PHONE)
  const options = await page.request.get('/api/terminals/options')
  await expectOk(options, 'GET /api/terminals/options')
  const { shells } = (await options.json()) as { shells: { id: string }[] }
  const started = await page.request.post('/api/terminals', {
    data: { shell: shells[0]!.id, cwd: work },
  })
  await expectOk(started, 'POST /api/terminals')
  const { id } = (await started.json()) as { id: string }

  const inputs: string[] = []
  page.on('websocket', (socket) =>
    socket.on('framesent', ({ payload }) => {
      const message = JSON.parse(String(payload)) as { type: string; data: string }
      if (message.type === 'input') inputs.push(message.data)
    }),
  )
  const button = (name: string) => page.getByRole('button', { name, exact: true })
  const [field, send] = [page.getByRole('textbox', { name: 'Type a command' }), button('Send')]
  const direct = button('Direct typing')
  const keys = ['Esc', 'Tab', 'Ctrl', 'Ctrl+C', 'Paste', 'Left', 'Up', 'Down', 'Right'].map(button)

  try {
    await page.goto(`/terminals/${id}`)
    await expect(send).toBeEnabled({ timeout: SHELL_STARTS_MS })

    const boxes = await Promise.all([...keys, direct, send, button('Terminal options')].map(boxOf))
    for (const [i, box] of boxes.entries()) {
      expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(SMALLEST_PX)
      expect(Math.min(box.x, box.y)).toBeGreaterThanOrEqual(0)
      expect(box.x + box.width).toBeLessThanOrEqual(PHONE.width)
      expect(box.y + box.height).toBeLessThanOrEqual(PHONE.height)
      const isApart = (other: typeof box) =>
        box.x + box.width <= other.x ||
        other.x + other.width <= box.x ||
        box.y + box.height <= other.y ||
        other.y + other.height <= box.y
      expect(boxes.slice(i + 1).every(isApart)).toBe(true)
    }
    const overflow = () =>
      page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
    expect(await overflow()).toBeLessThanOrEqual(0)

    await field.fill('echo phone-was-here')
    await send.tap()
    const output = page.locator('.xterm-rows > div').filter({ hasText: /^phone-was-here/ })
    await expect(output).toBeVisible({ timeout: SHELL_STARTS_MS })
    const last = await boxOf(output)
    expect(last.y + last.height).toBeLessThanOrEqual((await boxOf(keys[0]!)).y)
    await expect(field).toHaveValue('')

    await field.tap()
    inputs.length = 0
    for (const name of ['Esc', 'Tab', 'Left', 'Up', 'Down', 'Right', 'Ctrl+C']) {
      await button(name).tap()
      await expect(field).toBeFocused()
    }
    expect(inputs.map((data) => data.replace('\x1bO', '\x1b['))).toEqual([
      '\x1b',
      '\t',
      '\x1b[D',
      '\x1b[A',
      '\x1b[B',
      '\x1b[C',
      '\x03',
    ])

    await direct.tap()
    await expect(field).toBeHidden()
    inputs.length = 0
    await page.keyboard.press('x')
    await button('Ctrl').tap()
    await page.keyboard.press('c')
    await expect.poll(() => inputs).toEqual(['x', '\x03'])
    await direct.tap()
    await expect(field).toBeFocused()

    await button('Terminal options').tap()
    await button('Rename').tap()
    await page.getByRole('textbox', { name: 'Name' }).fill('phone')
    await page.keyboard.press('Enter')
    await expect(page.getByTestId('narrow-title')).toHaveText('phone')
    await button('Terminal options').tap()
    await button('Pin').tap()
    await button('Terminal options').tap()
    await expect(button('Unpin')).toBeVisible()
    expect(await overflow()).toBeLessThanOrEqual(0)
  } finally {
    await page.request.delete(`/api/terminals/${id}?force=1`, {
      headers: { 'Content-Type': 'application/json' },
    })
  }
})
