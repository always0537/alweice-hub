// The Hub's own commands (PRD-21). The list comes from the core (`GET /api/commands`; ADR-21-1:
// it is defined once, in the core): what a command is called, its arguments, the words that show it
// and who carries it out are the list's. Those the agent runs are sent to the core; for those the
// web app runs (`runs: 'web'`), what they do is written here in the web app: the list of earlier
// conversations (`useEarlier.ts`), the plugins of the project (`ProjectPlugins.vue`, PRD-54) and
// restarting the conversation (`restart.ts`, PRD-74). The last two are known here by name too: the
// Hub of another machine can be too old to list them, and they must not go to the agent as a message
// then.
//
// Text typed into the conversation's field is a command when it starts with `/` and the name of a
// command on the list, in the same case and with nothing before the `/`, and the name is followed
// by whitespace (a new line too) or nothing (PRD-21 decision 3). The rest, trimmed, is its
// arguments; none when it is empty. Anything else, `/` or not, is a message sent as typed.
//
// The list is read once the sign-in is ready (quietly: failing leaves only `error` set) and kept,
// since the core and the web app ship together; a read that failed is tried again when the
// command list opens or text starting with `/` is sent.
import { computed, ref, type ComputedRef, type Ref } from 'vue'
import { getCommands, ApiError, Unreachable, type CommandSpec, type MachineId } from './api'

/** One machine's list (PRD-33: another machine's Hub has its own, `GET /api/commands` there). */
interface Store {
  commands: Ref<CommandSpec[] | null>
  error: Ref<string>
  loading: Promise<CommandSpec[]> | null
  // Whether the read under way is quiet.
  loadingQuiet: boolean
}

const stores = new Map<MachineId, Store>()
// Bumped on reset: a read still under way then does not fill the list of the next sign-in.
let generation = 0

// Kept for the code only (never shown): why the last read failed without an ApiError.
const UNREACHABLE = 'The core could not be reached'

function storeOf(m: MachineId): Store {
  let store = stores.get(m)
  if (!store) {
    store = { commands: ref(null), error: ref(''), loading: null, loadingQuiet: false }
    stores.set(m, store)
  }
  return store
}

/**
 * Reads machine `m`'s list unless it is there already; calls made while a read is under way share
 * it. `quiet`: failing to reach the core does not show "Can't reach". Rejects as the read did. A
 * call that is not quiet joining a quiet read that could not reach the core reads once more, not
 * quietly: what failed is then shown.
 */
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

/**
 * The list of machine `machine` (`null` until read), why the last read failed (`''` if it did not)
 * and `load`. `machine` may change (a getter): each machine keeps its own list.
 */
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

/** Forgets every list, as on signing out. */
export function resetCommands(): void {
  generation++
  for (const store of stores.values()) {
    store.commands.value = null
    store.error.value = ''
    store.loading = null
  }
}

/** Opens the plugins of the conversation's project. */
export const PLUGINS = 'plugins'
/** Restarts the conversation's agent. */
export const RELOAD = 'reload'

/**
 * The command `text` is, by the list: its name, and its arguments when there are any. `null` for
 * anything that is not a command on the list, but for `/plugins` and `/reload`, which always are.
 */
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

/** As `parseCommand`, for the commands the web app carries out only. */
export function parseWebCommand(
  text: string,
  list: readonly CommandSpec[] | null,
): { name: string; args?: string } | null {
  return parseCommand(text, list?.filter((spec) => spec.runs === 'web') ?? null)
}
