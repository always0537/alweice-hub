// The system prompts of a machine's agents (PRD-65), as the tests of them share: files with a state,
// which a save really changes and one made over other content does not, as the core has it. It
// answers the two routes, and the watch and the stats of the files; anything else goes to the
// `fetch` that was there.
import { flushPromises } from '@vue/test-utils'
import { vi } from 'vitest'
import type { PromptFile } from '../src/prompts'
import { calls, error } from './harness'

export type FakeAgent = Partial<PromptFile> & { id: string }
type Reply = { status: number; body?: unknown } | 'network-error'

export const hashOf = (content: string | null) => (content === null ? null : `h:${content}`)
export const sizeOf = (content: string | null) =>
  content === null ? null : new TextEncoder().encode(content).length

/** Lets every answer on its way arrive. */
export async function arrive() {
  for (let i = 0; i < 20; i++) await flushPromises()
}

export function fakePrompts(agents: FakeAgent[], m = 'local') {
  const base = m === 'local' ? '' : `/api/machines/${m}`
  let clock = 1000
  /** By the real path. */
  const disk = new Map<string, { content: string | null; mtime: number }>()
  const list = agents.map((agent) => {
    const { content = `text of ${agent.id}`, ...over } = agent
    const path = over.path ?? `/h/${agent.id}/CLAUDE.md`
    const real = over.linkTo ?? path
    if (!disk.has(real)) disk.set(real, { content, mtime: ++clock })
    return { name: agent.id.toLowerCase(), ...over, path, real }
  })
  let failRead: Reply | null = null
  const failSave = new Map<string, Reply>()
  let lost: 'written' | 'unwritten' | null = null
  let readGate: Promise<void> | null = null
  let saveGate: Promise<void> | null = null
  const find = (id: string) => list.find((agent) => agent.id === id)!

  function promptOf(agent: (typeof list)[number]): PromptFile {
    const { content, mtime } = disk.get(agent.real)!
    const { real, ...over } = agent
    const isOk = (over.state ?? 'ok') === 'ok'
    return {
      linkTo: null,
      state: 'ok',
      error: null,
      maxBytes: null,
      instead: null,
      overrides: null,
      sharedWith: list.filter((x) => x !== agent && x.real === real).map((x) => x.id),
      size: sizeOf(content),
      mtime: content === null ? null : mtime,
      content: isOk ? content : null,
      hash: isOk ? hashOf(content) : null,
      ...over,
    }
  }

  async function read(): Promise<Reply> {
    // As the files are now, whenever the answer comes.
    const prompts = list.map(promptOf)
    const failure = failRead
    await readGate
    return failure ?? { status: 200, body: { prompts } }
  }

  async function save(id: string, body: { base: string | null; content: string | null }) {
    await saveGate
    const failure = failSave.get(id)
    if (failure) return failure
    const agent = find(id)
    const file = disk.get(agent.real)!
    if (lost === 'unwritten') return 'network-error'
    if (hashOf(file.content) !== body.base) return error(409, 'CHANGED', 'the file has changed')
    Object.assign(file, { content: body.content, mtime: ++clock })
    if (lost === 'written') return 'network-error'
    return { status: 200, body: { prompt: promptOf(agent) } }
  }

  function stat(path: string) {
    const file = disk.get(list.find((agent) => agent.path === path)?.real ?? path)
    if (!file || file.content === null) return { path, kind: 'missing' }
    return { path, kind: 'file', size: sizeOf(file.content), mtime: file.mtime }
  }

  function route(method: string, path: string, body: string): Promise<Reply> | null {
    if (!path.startsWith(`${base}/api/`)) return null
    const rest = path.slice(base.length)
    if (method === 'GET' && rest === '/api/agents/prompts') return read()
    const [, id] = /^\/api\/agents\/([^/]+)\/prompt$/.exec(rest) ?? []
    if (method === 'PUT' && id !== undefined) return save(id, JSON.parse(body))
    if (rest !== '/api/files/watch' && rest !== '/api/files/stat') return null
    const { paths } = JSON.parse(body) as { paths: string[] }
    const answer = rest.endsWith('watch')
      ? { lease: 'L', watching: paths, fallback: [] }
      : { items: paths.map(stat) }
    return Promise.resolve({ status: 200, body: answer })
  }

  const before = globalThis.fetch
  vi.stubGlobal('fetch', async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? 'GET'
    const body = init.body as string | undefined
    const reply = route(method, path, body ?? '')
    if (reply === null) return before(path, init)
    calls.push({ method, path, headers: init.headers as Record<string, string>, body })
    const answer = await reply
    if (answer === 'network-error') throw new TypeError('Failed to fetch')
    return new Response(JSON.stringify(answer.body), { status: answer.status })
  })

  /** Answers wait until the function returned is called. */
  function gate(set: (gate: Promise<void> | null) => void) {
    let open!: () => void
    set(new Promise<void>((resolve) => (open = resolve)))
    return () => {
      set(null)
      open()
    }
  }

  return {
    contentOf: (id: string) => disk.get(find(id).real)!.content,
    /** Someone else writes the file, or removes it. */
    set(id: string, content: string | null) {
      Object.assign(disk.get(find(id).real)!, { content, mtime: ++clock })
    },
    change(id: string, over: Partial<PromptFile>) {
      Object.assign(find(id), over)
    },
    /** The agent is no longer registered. */
    remove(id: string) {
      list.splice(list.indexOf(find(id)), 1)
    },
    /** A file no agent has as its own: one that is read instead. */
    setFile(path: string, content: string | null) {
      disk.set(path, { content, mtime: ++clock })
    },
    failReads: (reply: Reply | null) => void (failRead = reply),
    failSaves(id: string, reply: Reply | null) {
      if (reply) failSave.set(id, reply)
      else failSave.delete(id)
    },
    /** No answer comes to a save, which was made or was not. */
    loseSaves: (how: 'written' | 'unwritten' | null) => void (lost = how),
    holdReads: () => gate((g) => (readGate = g)),
    holdSaves: () => gate((g) => (saveGate = g)),
    reads: () =>
      calls.filter((c) => c.method === 'GET' && c.path === `${base}/api/agents/prompts`).length,
    /** The body of every save, with whose it was, oldest first. */
    saves: () =>
      calls
        .filter((c) => c.method === 'PUT' && c.path.startsWith(`${base}/api/agents/`))
        .map((c) => ({
          id: c.path.slice(`${base}/api/agents/`.length, -'/prompt'.length),
          ...(JSON.parse(c.body!) as { base: string | null; content: string | null }),
        })),
  }
}

/** Another window changes what is kept in this browser, and this one hears of it. */
export function elsewhere(key: string, value: unknown) {
  if (value === null) localStorage.removeItem(key)
  else localStorage.setItem(key, JSON.stringify(value))
  window.dispatchEvent(new StorageEvent('storage', { key }))
}
