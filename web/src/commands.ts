import { computed, ref, type ComputedRef, type Ref } from 'vue'
import { getCommands, ApiError, Unreachable, type CommandSpec, type MachineId } from './api'

interface Store {
  commands: Ref<CommandSpec[] | null>
  error: Ref<string>
  loading: Promise<CommandSpec[]> | null
  loadingQuiet: boolean
}

const stores = new Map<MachineId, Store>()
let generation = 0

const UNREACHABLE = 'The core could not be reached'

function storeOf(m: MachineId): Store {
  let store = stores.get(m)
  if (!store) {
    store = { commands: ref(null), error: ref(''), loading: null, loadingQuiet: false }
    stores.set(m, store)
  }
  return store
}

function load(m: MachineId, { quiet = false }: { quiet?: boolean } = {}): Promise<CommandSpec[]> {
  const store = storeOf(m)
  if (store.commands.value !== null) return Promise.resolve(store.commands.value)
  if (store.loading) {
    if (quiet || !store.loadingQuiet) return store.loading
    return store.loading.catch((e: unknown) => {
      if (e instanceof Unreachable) return load(m)
      throw e
    })
  }
  const started = generation
  const read = (async () => {
    try {
      const list = await getCommands({ quiet }, m)
      if (started === generation) {
        store.commands.value = list
        store.error.value = ''
      }
      return list
    } catch (e) {
      if (started === generation) store.error.value = e instanceof ApiError ? e.message : UNREACHABLE
      throw e
    } finally {
      if (started === generation) store.loading = null
    }
  })()
  store.loading = read
  store.loadingQuiet = quiet
  return read
}

export function useCommands(machine: MachineId | (() => MachineId) = 'local'): {
  commands: ComputedRef<CommandSpec[] | null>
  error: ComputedRef<string>
  load: (opts?: { quiet?: boolean }) => Promise<CommandSpec[]>
} {
  const m = typeof machine === 'function' ? machine : () => machine
  return {
    commands: computed(() => storeOf(m()).commands.value),
    error: computed(() => storeOf(m()).error.value),
    load: (opts) => load(m(), opts),
  }
}

export function resetCommands(): void {
  generation++
  for (const store of stores.values()) {
    store.commands.value = null
    store.error.value = ''
    store.loading = null
  }
}

export const PLUGINS = 'plugins'
export const RELOAD = 'reload'

export function parseCommand(
  text: string,
  list: readonly CommandSpec[] | null,
): { name: string; args?: string } | null {
  if (!text.startsWith('/') || !list) return null
  for (const name of new Set([...list.map((spec) => spec.name), PLUGINS, RELOAD])) {
    const head = `/${name}`
    if (!text.startsWith(head)) continue
    const next = text.charAt(head.length)
    if (next !== '' && !/\s/.test(next)) continue
    const args = text.slice(head.length).trim()
    return args === '' ? { name } : { name, args }
  }
  return null
}

export function parseWebCommand(
  text: string,
  list: readonly CommandSpec[] | null,
): { name: string; args?: string } | null {
  return parseCommand(text, list?.filter((spec) => spec.runs === 'web') ?? null)
}
