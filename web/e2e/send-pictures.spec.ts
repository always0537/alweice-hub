import type { Locator, Page } from '@playwright/test'
import {
  addAgent,
  expect,
  freshLog,
  removeAgents,
  signIn,
  startConversation,
  test,
  work,
  writeScript,
} from './helpers'

// Sending pictures (PRD-51) with a real browser and a real core: large ones are drawn again smaller
// and the right way up, the message shows them, also after a reload, and all of it fits a phone.
// The rest is in tests/add-pictures.test.ts.
const AGENT = 'e2e send pictures'

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

/** A picture 3000 px wide and 1000 px high: red on the left, blue on the right. */
async function drawn(page: Page, type: string): Promise<Buffer> {
  const url = await page.evaluate((type) => {
    const canvas = document.createElement('canvas')
    canvas.width = 3000
    canvas.height = 1000
    const ctx = canvas.getContext('2d')!
    ctx.fillStyle = '#f00'
    ctx.fillRect(0, 0, 1500, 1000)
    ctx.fillStyle = '#00f'
    ctx.fillRect(1500, 0, 1500, 1000)
    return canvas.toDataURL(type)
  }, type)
  return Buffer.from(url.slice(url.indexOf(',') + 1), 'base64')
}

/** `jpeg` marked (EXIF) as taken with the camera held upright: its left side is the top. */
function heldUpright(jpeg: Buffer): Buffer {
  const exif = Buffer.from(
    'ffe1002245786966000049492a00080000000100120103000100000006000000' + '00000000',
    'hex',
  )
  return Buffer.concat([jpeg.subarray(0, 2), exif, jpeg.subarray(2)])
}

/** The size of the picture `img` shows, and the colors at its top left and bottom right. */
const looksOf = (img: Locator) =>
  img.evaluate((el: HTMLImageElement) => {
    const canvas = document.createElement('canvas')
    const [width, height] = [el.naturalWidth, el.naturalHeight]
    canvas.width = width
    canvas.height = height
    const ctx = canvas.getContext('2d')!
    ctx.drawImage(el, 0, 0)
    const at = (x: number, y: number) => {
      const [r, , b] = ctx.getImageData(x, y, 1, 1).data
      return r! > 200 && b! < 50 ? 'red' : b! > 200 && r! < 50 ? 'blue' : 'other'
    }
    return { width, height, from: at(5, 5), to: at(width - 5, height - 5) }
  })

test('large pictures are sent smaller and stay in the message', async ({ page }) => {
  const done = { type: 'turn_ended', data: { reason: 'done' } }
  const steps = [
    { type: 'text', data: { messageId: 'm1', delta: 'Seen.' } },
    { type: 'usage', data: { used: 46210, size: 200000 } },
    done,
  ]
  // With all the composer's toolbar can hold, which a phone's width has to fit.
  const start = {
    models: [{ id: 'm1', name: 'A model with a long name' }],
    model: 'm1',
    modes: [{ id: 'default', name: 'Ask permissions' }],
    mode: 'default',
  }
  writeScript({ log: freshLog('send-pictures'), live: { start, prompts: [{ steps }, { steps }] } })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await startConversation(page, work, 'Hello')
  await expect(page.getByTestId('content').getByText('Seen.')).toBeVisible()

  const files = [
    { name: 'wide.png', mimeType: 'image/png', buffer: await drawn(page, 'image/png') },
    {
      name: 'photo.jpg',
      mimeType: 'image/jpeg',
      buffer: heldUpright(await drawn(page, 'image/jpeg')),
    },
  ]
  await page.getByTestId('picture-input').setInputFiles(files)
  const tiles = page.getByTestId('composer-picture')
  await expect(tiles).toHaveCount(2)
  for (const tile of await tiles.all()) await expect(tile).toHaveAttribute('data-state', 'ready')

  await page.setViewportSize({ width: 320, height: 640 })
  const send = page.getByTestId('send')
  for (const button of [page.getByTestId('add-pictures'), send, ...(await page.getByTestId('remove-picture').all())]) {
    await expect(button).toBeInViewport({ ratio: 1 })
    // Nothing lies over it.
    await button.click({ trial: true })
  }

  await send.click()
  await expect(tiles).toHaveCount(0)
  const sent = page.getByTestId('content').getByTestId('sent-picture')
  const seen = async () => {
    await expect(sent).toHaveCount(2)
    for (const tile of await sent.all()) await expect(tile).toHaveAttribute('data-state', 'shown')
    expect(await looksOf(sent.nth(0).locator('img'))).toEqual({
      width: 2000,
      height: 667,
      from: 'red',
      to: 'blue',
    })
    expect(await looksOf(sent.nth(1).locator('img'))).toEqual({
      width: 667,
      height: 2000,
      from: 'red',
      to: 'blue',
    })
  }
  await seen()
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.reload()
  await seen()

  await sent.nth(1).getByRole('button').click()
  const enlarged = page.getByTestId('picture-enlarged')
  await expect(enlarged.getByRole('img')).toBeInViewport({ ratio: 1 })
  await page.keyboard.press('Escape')
  await expect(enlarged).toHaveCount(0)
})
