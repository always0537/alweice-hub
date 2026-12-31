import type { MachineId } from './api'

type RouteLike = { path: string; params: Record<string, unknown> }

export function onConversation(route: { path: string }): boolean {
  return route.path.startsWith('/sessions/') || /^\/m\/[^/]+\/sessions\//.test(route.path)
}

export function selectedSessionId(route: RouteLike): string | null {
  return onConversation(route) ? String(route.params.id) : null
}

export function selectedTerminalId(route: RouteLike): string | null {
  return /^(\/m\/[^/]+)?\/terminals\//.test(route.path) ? String(route.params.id) : null
}

export function selectedMachine(route: RouteLike): MachineId {
  return route.path.startsWith('/m/') && typeof route.params.machine === 'string'
    ? route.params.machine
    : 'local'
}
