// Signing in to a service (PRD-72) with a real browser: the Hub is at `localhost` and the service at
// `127.0.0.1`, two sites, so the browser holds back the Hub's `Strict` cookie as it comes back.
// What the page shows and asks for otherwise is in tests/services.test.ts.
import { randomUUID } from 'node:crypto'
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http'
import { expect, type Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  closeSettings,
  coreUrl,
  openSettings,
  removeAgents,
  servicesPort,
  signIn,
  signOut,
  test,
  writeScript,
} from './helpers'

const url = coreUrl.replace('127.0.0.1', 'localhost')
test.use({ baseURL: url })

const service = `http://127.0.0.1:${servicesPort}`
const MORE_THAN_FIT = 20
const TOOLS = [
  {
    name: 'getThing',
    title: 'Get a thing',
    description: 'Reads one thing, with a_name_so_long_that_it_does_not_fit_on_a_phone_in_one_line.',
    inputSchema: { type: 'object' },
    annotations: { readOnlyHint: true },
  },
  { name: 'changeThing', description: 'Changes one thing.', inputSchema: { type: 'object' } },
  ...Array.from({ length: MORE_THAN_FIT }, (_, n) => ({
    name: `change${n}`,
    description: 'Changes one thing.',
    inputSchema: { type: 'object' },
  })),
]

/** The service: its MCP endpoint, its sign-in server and the page where the user allows the Hub. */
function fakeService() {
  const codes = new Set<string>()
  const tokens = new Set<string>()
  const seen = { exchanges: 0 }

  async function bodyOf(req: IncomingMessage): Promise<string> {
    let body = ''
    for await (const part of req) body += part
    return body
  }
  function json(res: ServerResponse, status: number, body: unknown, headers = {}) {
    res.writeHead(status, { 'Content-Type': 'application/json', ...headers })
    res.end(JSON.stringify(body))
  }
  function mcp(res: ServerResponse, { id, method, params }: any) {
    if (method === 'notifications/initialized') return res.writeHead(202).end()
    const result =
      method === 'initialize'
        ? {
            protocolVersion: params.protocolVersion,
            capabilities: { tools: {} },
            serverInfo: { name: 'fake', version: '1' },
          }
        : { tools: TOOLS }
    json(res, 200, { jsonrpc: '2.0', id, result })
  }

  const server = createServer(async (req, res) => {
    const { pathname, searchParams } = new URL(req.url!, service)
    const body = await bodyOf(req)
    switch (pathname) {
      case '/mcp': {
        const token = req.headers.authorization?.replace('Bearer ', '') ?? ''
        if (tokens.has(token)) return mcp(res, JSON.parse(body))
        const metadata = `Bearer resource_metadata="${service}/resource"`
        return json(res, 401, {}, { 'WWW-Authenticate': metadata })
      }
      case '/resource':
        return json(res, 200, { resource: `${service}/mcp`, authorization_servers: [service] })
      case '/.well-known/oauth-authorization-server':
        return json(res, 200, {
          issuer: service,
          authorization_endpoint: `${service}/authorize`,
          token_endpoint: `${service}/token`,
          registration_endpoint: `${service}/register`,
          code_challenge_methods_supported: ['S256'],
        })
      case '/register':
        return json(res, 201, { client_id: 'hub' })
      case '/authorize': {
        const code = randomUUID()
        codes.add(code)
        const back = new URL(searchParams.get('redirect_uri')!)
        back.searchParams.set('state', searchParams.get('state')!)
        back.searchParams.set('code', code)
        res.writeHead(200, { 'Content-Type': 'text/html' })
        const href = back.href.replaceAll('&', '&amp;')
        return res.end(`<!doctype html><title>Fake</title><a href="${href}">Allow</a>`)
      }
      case '/token': {
        seen.exchanges++
        if (!codes.delete(new URLSearchParams(body).get('code') ?? '')) {
          return json(res, 400, { error: 'invalid_grant' })
        }
        const token = randomUUID()
        tokens.add(token)
        return json(res, 200, { access_token: token, token_type: 'Bearer', expires_in: 3600 })
      }
      default:
        return json(res, 404, {})
    }
  })
  return {
    seen,
    listen: () =>
      new Promise<void>((resolve, reject) => {
        server.once('error', reject)
        server.listen(servicesPort, '127.0.0.1', resolve)
      }),
    close: () =>
      new Promise<void>((resolve) => {
        server.close(() => resolve())
        server.closeAllConnections()
      }),
  }
}

const AGENT = 'e2e services'
const ID = '00000072-aaaa-4aaa-8aaa-aaaaaaaaaaaa'
const TITLE = 'Services talk'

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

/** Services, open on a screen 320 px wide, has every button on it and nothing to scroll sideways. */
async function expectToFit(page: Page) {
  const content = page.getByTestId('settings-content')
  for (const box of [content, page.locator('html')]) {
    const [all, shown] = await box.evaluate((el) => [el.scrollWidth, el.clientWidth])
    expect(all).toBeLessThanOrEqual(shown!)
  }
  const controls = content
    .getByRole('button')
    .or(content.getByRole('switch'))
    .or(content.getByRole('textbox'))
  for (const control of await controls.all()) {
    const { x, width } = (await control.boundingBox())!
    expect(x).toBeGreaterThanOrEqual(0)
    expect(x + width).toBeLessThanOrEqual(320)
  }
}

test('sign in to a service, and out of it', async ({ page }) => {
  const fake = fakeService()
  await fake.listen()
  try {
    await signIn(page)
    // Asked once after signing in at an address where passkeys work.
    await page.getByRole('dialog').getByRole('button', { name: 'Not now' }).click()
    // For a switch, and for a project to choose.
    await addAgent(page, '~/.claude-e2e', AGENT)
    writeScript({
      existing: [{ agentSessionId: ID, title: TITLE, updatedAt: 1765000000 }],
      history: {
        [ID]: { items: [{ type: 'user', text: 'Hi' }], title: TITLE, updatedAt: 1765000000 },
      },
    })
    await addExisting(page, TITLE)
    await openSettings(page, 'services')
    const card = page.getByTestId('service-fake')
    await card.getByRole('button', { name: 'Connect', exact: true }).click()

    await expect(page).toHaveURL(new RegExp(`^${service}/authorize`))
    await page.getByRole('link', { name: 'Allow' }).click()
    await expect(card.getByTestId('service-state')).toHaveText('Connected')
    await expect(page).toHaveURL(`${url}/`)
    const tools = card.getByRole('button', { name: 'Tools (22)' })
    await tools.click()
    await expect(card.getByTestId('service-tools-read').getByTestId('tool-name')).toHaveText([
      'Get a thing',
    ])
    await expect(card.getByTestId('service-tools-write').getByTestId('tool-name')).toHaveCount(21)
    await test.step('the last tool is reached by scrolling the tools alone', async () => {
      const last = card.getByText('change19', { exact: true })
      await last.scrollIntoViewIfNeeded()
      await expect(last).toBeInViewport()
      await expect(tools).toBeInViewport()
    })
    await test.step('no control with the focus is under the row that sticks to the top', async () => {
      const sticky = card.getByTestId('service-tools-write').getByTestId('tools-all')
      const last = card.getByRole('group', { name: 'change19' })
      await last.getByRole('button', { name: 'Allow' }).focus()
      for (let n = 0; n < 40; n++) {
        await page.keyboard.press('Shift+Tab')
        const focused = (await page.locator(':focus').boundingBox())!
        const row = (await sticky.boundingBox())!
        expect(focused.y).toBeGreaterThanOrEqual(row.y + row.height - 4)
      }
    })
    const agent = card.getByRole('switch', { name: AGENT })
    await expect(agent).toBeChecked()
    await agent.click()
    await expect(agent).not.toBeChecked()
    await expect(agent).not.toHaveAttribute('aria-busy')

    await page.reload()
    await openSettings(page, 'services')
    await expect(card.getByTestId('service-state')).toHaveText('Connected')
    await expect(agent).not.toBeChecked()
    await tools.click()
    await expect(card.getByTestId('service-tool')).toHaveCount(22)
    expect(fake.seen.exchanges).toBe(1)

    const size = page.viewportSize()!
    await page.setViewportSize({ width: 320, height: 640 })
    await expectToFit(page)
    const project = page.getByTestId('services-project')
    await project.getByRole('button').click()
    await project.getByRole('option').nth(1).click()
    await card.getByRole('switch', { name: 'Claude Code' }).click()
    await expect(card.getByTestId('service-set')).toBeVisible()
    await expectToFit(page)
    await card.getByRole('button', { name: 'Use default' }).click()
    await project.getByRole('button').click()
    await project.getByRole('option', { name: 'All projects' }).click()
    await card.getByRole('button', { name: 'Disconnect' }).click()
    await expect(card.getByRole('button', { name: 'Connect', exact: true })).toBeVisible()
    await expect(card.getByTestId('service-sign-in-hint')).toBeVisible()
    const ownApp = page.getByTestId('service-own-app')
    await expect(ownApp.getByRole('textbox', { name: 'Client ID' })).toBeVisible()
    await expect(ownApp.getByTestId('service-app-hint')).toBeVisible()
    await expectToFit(page)

    await page.setViewportSize(size)
    await closeSettings(page)
    await signOut(page)
  } finally {
    await fake.close()
  }
})
