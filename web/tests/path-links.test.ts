// Which inline code names a file, where it points, and whether it exists on the conversation's
// machine (PRD-37 C7): the rules, the batched and remembered checks, and forgetting them on
// locking and signing out.
import { beforeEach, describe, expect, it } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import type { MachineView, Session, ToolItem } from '../src/api'
import {
  checkPath,
  knownPath,
  pathCandidate,
  resetPathLinks,
  resolvePath,
  toolFilePath,
} from '../src/files/pathLinks'
import { lockNow } from '../src/lock'
import { machinesState, resetMachines } from '../src/machines'
import { session } from '../src/session'
import { answer, calls, error, lastSocket, open, sessionOf, settle, state, useFakeCore } from './harness'

useFakeCore()

beforeEach(() => {
  resetPathLinks()
  resetMachines()
})

const m1 = (over: Partial<MachineView> = {}): MachineView =>
  ({
    id: 'm1',
    name: 'box',
    target: 'wc@box',
    os: 'windows',
    state: 'connected',
    reason: null,
    actions: [],
    warnings: [],
    compatible: true,
    remoteVersion: '0.8.0',
    remoteApi: 1,
    features: ['files'],
    ...over,
  }) as MachineView

const stats = () => calls.filter((c) => c.path.endsWith('/api/files/stat'))

describe('what looks like a path (V1)', () => {
  it('takes paths, file names and lines', () => {
    expect(pathCandidate('src/app.ts')).toEqual({ path: 'src/app.ts' })
    expect(pathCandidate('src/app.ts:42')).toEqual({ path: 'src/app.ts', line: 42 })
    expect(pathCandidate('app.ts:42:7')).toEqual({ path: 'app.ts', line: 42 })
    expect(pathCandidate('README.md')).toEqual({ path: 'README.md' })
    expect(pathCandidate('.env')).toEqual({ path: '.env' })
    expect(pathCandidate('src/components/')).toEqual({ path: 'src/components/' })
    expect(pathCandidate('./')).toEqual({ path: './' })
    expect(pathCandidate('~/notes/a.md')).toEqual({ path: '~/notes/a.md' })
    expect(pathCandidate('C:\\Users\\wc\\a.ts:3')).toEqual({ path: 'C:\\Users\\wc\\a.ts', line: 3 })
    expect(pathCandidate('C:\\Program Files\\x')).toEqual({ path: 'C:\\Program Files\\x' })
    expect(pathCandidate('  a.ts  ')).toEqual({ path: 'a.ts' })
    // Line 0 is no line.
    expect(pathCandidate('a.ts:0')).toEqual({ path: 'a.ts' })
  })

  it('leaves out commands, numbers, addresses and patterns', () => {
    for (const text of [
      'npm install',
      'npm install foo/bar',
      '1.5',
      'v1.2',
      'https://e.com/a.md',
      'src/**/*.ts',
      'a|b',
      '',
      '   ',
      'a.ts\nb.ts',
      'a/b\tc',
      `${'a/'.repeat(512)}x`,
      'C:12',
    ]) {
      expect(pathCandidate(text), text).toBeNull()
    }
    // 1024 characters is still a path.
    expect(pathCandidate(`${'a/'.repeat(511)}xy`)).not.toBeNull()
  })
})

describe('where a path points (V2)', () => {
  it('joins the working folder on this Linux machine', () => {
    machinesState.localOs = 'linux'
    expect(resolvePath('local', '/w', 'src/a.ts')).toBe('/w/src/a.ts')
    expect(resolvePath('local', '/w', '/etc/hosts')).toBe('/etc/hosts')
    expect(resolvePath('local', '/w', '~/x')).toBe('~/x')
    expect(resolvePath('local', '/w', '//srv/x')).toBeNull()
    expect(resolvePath('local', '/w', '\\\\srv\\s\\x')).toBeNull()
    expect(resolvePath('local', null, 'src/a.ts')).toBeNull()
    expect(resolvePath('local', null, '/etc/hosts')).toBe('/etc/hosts')
  })

  it('joins the working folder on another Windows machine', () => {
    machinesState.list = [m1()]
    expect(resolvePath('m1', 'C:\\w', 'src\\a.ts')).toBe('C:\\w\\src\\a.ts')
    expect(resolvePath('m1', 'C:\\w', 'D:\\x')).toBe('D:\\x')
    expect(resolvePath('m1', 'C:\\w', '\\\\srv\\s\\x')).toBeNull()
    // A network path only once joined is not checked either.
    expect(resolvePath('m1', '\\\\srv\\share', 'a.ts')).toBeNull()
  })
})

describe('which tool cards name one file (V3)', () => {
  const tool = (over: Partial<ToolItem>): ToolItem => ({ type: 'tool', title: 't', ok: true, ...over })
  const diff = { path: '/w/b.ts', oldText: 'a', newText: 'b' }

  it('reads, edits and writes of one file', () => {
    expect(toolFilePath(tool({ kind: 'read', target: '/w/a.ts' }))).toBe('/w/a.ts')
    expect(toolFilePath(tool({ kind: 'edit', target: 'b.ts', diff, input: null }))).toBe('/w/b.ts')
    expect(toolFilePath(tool({ kind: 'write', target: 'b.ts', diff, input: null }))).toBe('/w/b.ts')
    expect(toolFilePath(tool({ kind: 'edit', target: 'b.ts', diff, input: '' }))).toBe('/w/b.ts')
  })

  it('no other card', () => {
    // An edit of several files keeps the others in its input.
    expect(toolFilePath(tool({ kind: 'edit', target: 'b.ts', diff, input: 'c.ts\nd.ts' }))).toBeNull()
    for (const kind of ['search', 'execute', 'delete', 'move', 'picture', 'other'] as const) {
      expect(toolFilePath(tool({ kind, target: '/w/a.ts' })), kind).toBeNull()
    }
    expect(toolFilePath(tool({ target: '/w/a.ts' }))).toBeNull()
    expect(toolFilePath(tool({ kind: 'read' }))).toBeNull()
    expect(toolFilePath(tool({ kind: 'read', target: '' }))).toBeNull()
  })
})

describe('checking that paths exist (V4)', () => {
  it('asks once per tick, shares answers and remembers what exists', async () => {
    answer('POST /api/files/stat', {
      status: 200,
      body: {
        items: [
          { path: '/w/a', kind: 'file', size: 1, mtime: 1 },
          { path: '/w/b', kind: 'missing' },
        ],
      },
    })
    const a = checkPath('local', '/w/a')
    const b = checkPath('local', '/w/b')
    const again = checkPath('local', '/w/a')
    await flushPromises()
    expect(stats()).toHaveLength(1)
    expect(JSON.parse(stats()[0]!.body!)).toEqual({ paths: ['/w/a', '/w/b'], probe: true })
    expect(await a).toEqual({ path: '/w/a', kind: 'file', size: 1, mtime: 1 })
    expect(await b).toEqual({ path: '/w/b', kind: 'missing' })
    expect(await again).toEqual({ path: '/w/a', kind: 'file', size: 1, mtime: 1 })
    expect(knownPath('local', '/w/a')?.kind).toBe('file')
    expect(knownPath('local', '/w/b')).toBeNull()

    // Known: no request. Missing: asked again.
    expect(await checkPath('local', '/w/a')).toMatchObject({ kind: 'file' })
    await flushPromises()
    expect(stats()).toHaveLength(1)
    answer('POST /api/files/stat', { status: 200, body: { items: [{ path: '/w/b', kind: 'dir' }] } })
    const b2 = checkPath('local', '/w/b')
    await flushPromises()
    expect(stats()).toHaveLength(2)
    expect(JSON.parse(stats()[1]!.body!).paths).toEqual(['/w/b'])
    expect(await b2).toEqual({ path: '/w/b', kind: 'dir' })
    expect(knownPath('local', '/w/b')?.kind).toBe('dir')
  })

  it('asks each machine apart', async () => {
    machinesState.list = [m1()]
    answer('POST /api/files/stat', { status: 200, body: { items: [{ path: '/w/a', kind: 'file' }] } })
    answer('POST /api/machines/m1/api/files/stat', {
      status: 200,
      body: { items: [{ path: 'C:\\a', kind: 'file' }] },
    })
    const a = checkPath('local', '/w/a')
    const b = checkPath('m1', 'C:\\a')
    await flushPromises()
    expect(stats().map((c) => c.path)).toEqual([
      '/api/files/stat',
      '/api/machines/m1/api/files/stat',
    ])
    expect(JSON.parse(stats()[1]!.body!)).toEqual({ paths: ['C:\\a'], probe: true })
    expect((await a)?.kind).toBe('file')
    expect((await b)?.kind).toBe('file')
    expect(knownPath('m1', 'c:/A')?.kind).toBe('file')
  })

  it('gives null for a failed request, remembers nothing and stays quiet', async () => {
    answer('POST /api/files/stat', error(500, 'INTERNAL', 'x'), 'network-error')
    const a = checkPath('local', '/w/a')
    const b = checkPath('local', '/w/b')
    await flushPromises()
    expect(await a).toBeNull()
    expect(await b).toBeNull()
    expect(knownPath('local', '/w/a')).toBeNull()
    const c = checkPath('local', '/w/a')
    await flushPromises()
    expect(await c).toBeNull()
    expect(stats()).toHaveLength(2)
    expect(session.phase).not.toBe('unreachable')
  })

  it('drops what was on its way when reset', async () => {
    answer('POST /api/files/stat', { status: 200, body: { items: [{ path: '/w/a', kind: 'file' }] } })
    const a = checkPath('local', '/w/a')
    resetPathLinks()
    await flushPromises()
    expect(await a).toBeNull()
    expect(stats()).toHaveLength(0)
    expect(knownPath('local', '/w/a')).toBeNull()
  })
})

describe('forgetting what exists (V5)', () => {
  const hello = { machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } }

  /** Signed in on `path` with these sessions. */
  async function signedInOn(path: string, sessions: Session[]) {
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
    answer('GET /api/sessions/S1/items', 'pending')
    await open(path)
    lastSocket().serverOpen()
    lastSocket().serverSend(hello)
    await settle()
  }

  async function knowA() {
    answer('POST /api/files/stat', { status: 200, body: { items: [{ path: '/w/a', kind: 'file' }] } })
    void checkPath('local', '/w/a')
    await settle()
    expect(knownPath('local', '/w/a')?.kind).toBe('file')
  }

  it('on locking', async () => {
    await signedInOn('/', [sessionOf('S1')])
    await knowA()
    lockNow()
    await settle()
    expect(knownPath('local', '/w/a')).toBeNull()
  })

  it('on signing out', async () => {
    await signedInOn('/', [sessionOf('S1')])
    await knowA()
    session.signedIn = false
    await settle()
    expect(knownPath('local', '/w/a')).toBeNull()
  })
})
