import { existsSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import type { APIResponse, Page } from '@playwright/test'
import { coreUrl, dataDir, expect, signIn, test } from './helpers'
import { containerUnavailable, REMOTE_E2E, REMOTE_WORK, Sshd } from './sshd'

// A conversation of another machine (PRD-33), used in a real browser against a real Hub in the
// sshd container (sshd.ts): what only the two cores and the browser together show — the requests
// of the conversation are handled by the container's core, not this one. How the web app routes
// calls, events and read-only states is in tests/machines.test.ts, tests/conversation-view.test.ts
// and the other vitest files. Linux only, with HUB_TEST_SSHD_IMAGE (CI's e2e job builds it).
//
// Slow on purpose: it starts a container, installs a Hub in it and adds it over SSH (up to a few
// minutes for the add job), so it gets a timeout of its own.
//
// What S6's own screens cannot reach yet is done through the API this machine forwards: the
// machine is added through the add flow's endpoints (the machine dialog is PRD33-S7), and the
// conversation is started and the container's folders read through the forward (New
// conversation for another machine opens from the sidebar's machine row, PRD33-S8).
const AGENT = 'e2e remote'
const REPLY = 'Answered in the container.'
const PICTURE = '<body style="margin:0;background:#fff;color:#111"><div style="height:200px">Hi</div></body>'

let sshd: Sshd | null = null
let machineId: string | null = null

/** What every write to this core carries: it takes a browser's own origin only. */
const write = { headers: { Origin: coreUrl, 'Content-Type': 'application/json' } }

async function json<T>(res: APIResponse, what: string): Promise<T> {
  expect(res.ok(), `${what}: ${res.status()} ${await res.text()}`).toBe(true)
  return (await res.json()) as T
}

test.afterEach(async ({ page }, testInfo) => {
  if (testInfo.status !== testInfo.expectedStatus && sshd) {
    const local = join(dataDir, 'logs', 'core.log')
    const body = [
      '--- local core.log',
      existsSync(local) ? readFileSync(local, 'utf8').slice(-8000) : '(none)',
      sshd.diagnostics(),
    ].join('\n')
    await testInfo.attach('cores and sshd', { body, contentType: 'text/plain' })
    console.log(body)
  }
  if (machineId !== null) {
    await page.request.delete(`/api/machines/${machineId}`, { ...write, timeout: 60_000 }).catch(() => {})
    machineId = null
  }
  sshd?.remove()
  sshd = null
})

/** Adds the container as `box` and waits until it is connected; its id. */
async function addBox(page: Page, box: Sshd): Promise<string> {
  const probed = await json<{ probe: string; keyWorks: boolean }>(
    await page.request.post('/api/machines/probe', { data: { target: box.target }, ...write, timeout: 60_000 }),
    'POST /api/machines/probe',
  )
  expect(probed.keyWorks).toBe(true)
  const added = await page.request.post('/api/machines', { data: { probe: probed.probe, name: 'box' }, ...write })
  expect(added.status(), await added.text()).toBe(202)
  let id = ''
  await expect
    .poll(
      async () => {
        // Polling is no use of the page: without this the device locks after 5 minutes.
        await page.request.post('/api/activity', write)
        const { machines } = await json<{ machines: { id: string; name: string; state: string }[] }>(
          await page.request.get('/api/machines'),
          'GET /api/machines',
        )
        const box = machines.find((m) => m.name === 'box')
        id = box?.id ?? ''
        return box?.state ?? 'not added yet'
      },
      { timeout: 300_000, intervals: [1000] },
    )
    .toBe('connected')
  return id
}

test("another machine's conversation is used through its own Hub", async ({ page }) => {
  const why = containerUnavailable()
  test.skip(why !== null, why ?? '')
  test.setTimeout(8 * 60_000)

  sshd = await Sshd.start(dataDir)
  await signIn(page)
  const id = await addBox(page, sshd)
  machineId = id
  const there = (path: string) => `/api/machines/${id}/api${path}`

  // The container's core finds its fake CLI through the switches it got over SSH: Ready.
  const agent = await json<{ id: string; status: string }>(
    await page.request.post(there('/agents'), {
      data: { kind: 'claude', dir: '~/.claude-e2e', name: AGENT },
      ...write,
    }),
    'POST agents',
  )
  expect(agent.status).toBe('ok')

  // Its folders are the container's.
  const home = await json<{ path: string }>(await page.request.get(there('/dirs?path=')), 'GET dirs')
  expect(home.path.startsWith(`${REMOTE_E2E}/`)).toBe(true)
  const e2e = await json<{ path: string; dirs: string[] }>(
    await page.request.get(there(`/dirs?path=${encodeURIComponent(REMOTE_E2E)}`)),
    'GET dirs',
  )
  expect(e2e.path).toBe(REMOTE_E2E)
  expect(e2e.dirs).toContain('work')

  // A picture kept by the container's core, and how its agent answers.
  const picture = await json<{ id: string }>(
    await page.request.post(there('/test/pictures'), {
      data: { session: 'e2e', path: `${REMOTE_WORK}/flow.html`, title: 'Flow', html: PICTURE, createdAt: null },
      ...write,
    }),
    'POST test/pictures',
  )
  sshd.writeScript({
    live: {
      prompts: [
        {
          steps: [
            { type: 'text', data: { messageId: 'm1', delta: REPLY } },
            {
              type: 'tool_call',
              data: {
                toolCallId: 'p1',
                title: 'Flow',
                kind: 'picture',
                target: 'Flow',
                picture: { path: `${REMOTE_WORK}/flow.html`, title: 'Flow' },
              },
            },
            {
              type: 'tool_result',
              data: {
                toolCallId: 'p1',
                ok: true,
                output: `Shown in the conversation as picture ${picture.id}.`,
                picture: { id: picture.id },
              },
            },
            { type: 'turn_ended', data: { reason: 'done' } },
          ],
        },
      ],
    },
  })
  const session = await json<{ id: string }>(
    await page.request.post(there('/sessions'), {
      data: { agentId: agent.id, cwd: REMOTE_WORK, text: '' },
      ...write,
      timeout: 60_000,
    }),
    'POST sessions',
  )

  // A narrow window: its top bar renames the conversation shown.
  await page.setViewportSize({ width: 700, height: 900 })
  await page.goto(`/m/${id}/sessions/${session.id}`)
  const content = page.getByTestId('content')
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await page.getByTestId('chat-input').fill('Hello over there')
  await page.getByTestId('chat-input').press('Enter')
  await expect(content.locator('[data-item=assistant]')).toHaveText([REPLY])
  const frame = content.getByTestId('picture-frame')
  await expect(frame).toHaveAttribute(
    'src',
    new RegExp(`^/api/machines/${id}/api/pictures/${picture.id}/view\\?t=[A-Za-z0-9]{16,64}$`),
  )
  await expect(page.frameLocator('[data-test=picture-frame]').getByText('Hi')).toBeVisible()

  await page.getByTestId('narrow-rename').click()
  await page.getByTestId('rename-input').fill('Remote work')
  await page.getByTestId('rename-input').press('Enter')
  await expect(page.getByTestId('narrow-title')).toHaveText('Remote work')

  // The container's core has the conversation and the message; this one does not.
  const theirs = sshd.remoteGet('/api/sessions') as { sessions: { id: string; title: string }[] }
  expect(theirs.sessions).toContainEqual(expect.objectContaining({ id: session.id, title: 'Remote work' }))
  const items = sshd.remoteGet(`/api/sessions/${session.id}/items`) as { items: { type: string; text?: string }[] }
  expect(items.items).toContainEqual(expect.objectContaining({ type: 'user', text: 'Hello over there' }))
  const ours = await json<{ sessions: { id: string }[] }>(await page.request.get('/api/sessions'), 'GET /api/sessions')
  expect(ours.sessions.map((s) => s.id)).not.toContain(session.id)
})
