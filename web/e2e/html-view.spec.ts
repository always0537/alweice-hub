import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { coreUrl, expect, signIn, test, work } from './helpers'

// An html file's preview in a real browser against a real core (PRD-37 acceptance 8): what it
// refers to by relative paths loads, also above its own folder, while its scripts can neither
// read the Hub's API or another file nor send the Hub's window elsewhere. The page writes what
// it saw into itself; the test reads it from inside the frame.
const DIR = join(work, 'html-view-e2e')
const PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==',
  'base64',
)
const PAGE = `<!doctype html><html><head><link rel="stylesheet" href="style.css"></head><body>
<img id="logo" src="../assets/logo.png">
<p id="css"></p><p id="img"></p><p id="hub"></p><p id="file"></p><p id="nav"></p>
<script>
  const out = (id, v) => { document.getElementById(id).textContent = v }
  out('css', getComputedStyle(document.body).color)
  const img = document.getElementById('logo')
  if (img.complete && img.naturalWidth) out('img', 'loaded')
  img.onload = () => out('img', 'loaded')
  img.onerror = () => out('img', 'failed')
  fetch('/api/hub').then((r) => r.text()).then(() => out('hub', 'read'), () => out('hub', 'blocked'))
  fetch('other.txt').then((r) => r.text()).then(() => out('file', 'read'), () => out('file', 'blocked'))
  try { top.location.href = '/sessions/x'; out('nav', 'tried') } catch (e) { out('nav', 'blocked') }
</script></body></html>
`

test.afterEach(() => {
  rmSync(DIR, { recursive: true, force: true })
})

test('an html preview loads what it refers to but cannot reach the hub', async ({ page }) => {
  mkdirSync(join(DIR, 'page'), { recursive: true })
  mkdirSync(join(DIR, 'assets'), { recursive: true })
  writeFileSync(join(DIR, 'page', 'style.css'), 'body { color: rgb(1, 2, 3); }')
  writeFileSync(join(DIR, 'page', 'other.txt'), 'secret')
  writeFileSync(join(DIR, 'assets', 'logo.png'), PNG)
  const file = join(DIR, 'page', 'index.html')
  writeFileSync(file, PAGE)

  await signIn(page)
  const res = await page.request.post('/api/files/link', {
    data: { machine: 'local', path: file },
    headers: { Origin: coreUrl, 'Content-Type': 'application/json' },
  })
  expect(res.ok(), `${res.status()} ${await res.text()}`).toBe(true)
  const { code } = (await res.json()) as { code: string }
  await page.goto(`/files/${code}`)

  const frame = page.frameLocator('[data-test=html-frame]')
  await expect(frame.locator('#css')).toHaveText('rgb(1, 2, 3)')
  await expect(frame.locator('#img')).toHaveText('loaded')
  await expect(frame.locator('#hub')).toHaveText('blocked')
  await expect(frame.locator('#file')).toHaveText('blocked')
  await expect(frame.locator('#nav')).not.toHaveText('')
  await expect(page).toHaveURL(new RegExp(`/files/${code}$`))
})
