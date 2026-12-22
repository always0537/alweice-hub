// A core that answers what a test of the files panel does not answer itself, so that a test says
// only what it is about.
import { beforeEach, vi } from 'vitest'
import { answer, calls, fakeFetch } from './harness'
import { page } from './tree-helpers'

/**
 * What a test does not answer itself: any folder is there and empty, any file a tab shows is `x`,
 * a file's code is its path, and every stat says a path is unchanged (`kinds` for others).
 */
export let kinds: Record<string, string> = {}
let set = new Set<string>()
export const give = (key: string, ...r: Parameters<typeof answer> extends [string, ...infer R] ? R : never) => {
  set.add(key)
  answer(key, ...r)
}

function anyCore(path: string, init: RequestInit = {}): Promise<Response> {
  const method = init.method ?? 'GET'
  if (set.has(`${method} ${path}`)) return fakeFetch(path, init)
  const json = (body: unknown) => {
    calls.push({ method, path, headers: {}, body: init.body as string | undefined })
    return Promise.resolve(new Response(JSON.stringify(body), { status: 200 }))
  }
  const home = (p: string) => (p === '~' ? '/home/u' : p)
  const list = /\/api\/files\/list\?path=([^&]*)&offset=0$/.exec(path)
  if (list) return json(page(home(decodeURIComponent(list[1]!)), []).body)
  if (/\/api\/files\/content\?/.test(path)) {
    return Promise.resolve(
      new Response('x', {
        status: 200,
        headers: { 'X-File-Size': '1', 'X-File-Mtime': '1', 'X-File-Kind': 'text' },
      }),
    )
  }
  if (path === '/api/files/link') {
    const { machine, path: p } = JSON.parse(String(init.body)) as { machine: string; path: string }
    return json({ code: encodeURIComponent(`${machine}:${p}`).replace(/%/g, '_') })
  }
  if (path === '/api/files/link/resolve') {
    const { code } = JSON.parse(String(init.body)) as { code: string }
    const [machine, p] = decodeURIComponent(code.replace(/_/g, '%')).split(':')
    return json({ machine, path: p })
  }
  if (/\/api\/files\/watch$/.test(path)) return json({ lease: 'L1', watching: [], fallback: [] })
  if (/\/api\/files\/stat$/.test(path)) {
    const { paths } = JSON.parse(String(init.body)) as { paths: string[] }
    return json({
      items: paths.map((p) => ({ path: home(p), kind: kinds[p] ?? 'dir', size: 1, mtime: 1 })),
    })
  }
  return fakeFetch(path, init)
}

/** Call after `useFakeCore()`. */
export function useAnyCore(): void {
  beforeEach(() => {
    kinds = {}
    set = new Set()
    vi.stubGlobal('fetch', vi.fn(anyCore))
  })
}
