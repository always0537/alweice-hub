import { flushPromises } from '@vue/test-utils'
import type { MachineView, Session, UpdateResult } from '../src/api'
import { answer, lastSocket, open, settle, state } from './harness'

export async function flush() {
  for (let i = 0; i < 5; i++) await flushPromises()
}

export type Listed = MachineView & {
  update: UpdateResult | null
  hasUpdate: boolean
  newerThanLocal: boolean
}

export const machine = (id: string, over: Partial<Listed> = {}): Listed => ({
  id,
  name: `box-${id}`,
  target: `wc@${id}`,
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.8.0',
  remoteApi: 1,
  update: null,
  hasUpdate: false,
  newerThanLocal: false,
  ...over,
})

export const ok = (body: unknown) => ({ status: 200, body })

export const machineList = (machines: Listed[], over: Record<string, unknown> = {}) =>
  ok({
    machines,
    configHosts: [],
    latest: '0.9.0',
    local: { version: '0.8.0', api: 1, update: null, hasUpdate: false },
    batch: null,
    ...over,
  })

export const localHub = (over: Record<string, unknown> = {}) => ({
  local: { version: '0.8.0', api: 1, update: null, hasUpdate: false, ...over },
})

export const failedResult = (message: string): UpdateResult => ({
  status: 'failed',
  step: null,
  message,
  log: null,
  kept: null,
  rollbackFailed: false,
})

let seq = 0
export async function send(type: string, data: unknown) {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: null, data })
  await flush()
}

export async function sayHello(machines: Listed[]) {
  seq = 0
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: Object.fromEntries(machines.map((m) => [m.id, `R-${m.id}`])) },
  })
  await flush()
}

export async function openHub(
  machines: Listed[],
  over: Record<string, unknown> = {},
  sessions: Record<string, Session[]> = {},
  path = '/',
) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/machines', machineList(machines, over))
  answer('GET /api/sessions', ok({ sessions: sessions.local ?? [], seq: 0, run: 'R' }))
  for (const m of machines) {
    answer(
      `GET /api/machines/${m.id}/api/sessions`,
      ok({ sessions: sessions[m.id] ?? [], seq: 0, run: `R-${m.id}` }),
    )
    answer(`GET /api/machines/${m.id}/api/agents`, ok({ agents: [] }))
  }
  await open(path)
  await sayHello(machines)
  await settle()
}
