// The Hub's own commands (PRD-21). The list comes from the core (`GET /api/commands`; ADR-21-1:
// it is defined once, in the core), so nothing here knows any command by name: what a command is
// called, its arguments and the words that show it are the list's.
//
// Text typed into the conversation's field is a command when it starts with `/` and the name of a
// command on the list, in the same case and with nothing before the `/`, and the name is followed
// by whitespace (a new line too) or nothing (PRD-21 decision 3). The rest, trimmed, is its
// arguments; none when it is empty. Anything else, `/` or not, is a message sent as typed.
//
// The list is read once the sign-in is ready (quietly: failing leaves only `error` set) and kept,
// since the core and the web app ship together; a read that failed is tried again when the
// command list opens or text starting with `/` is sent.
import { ref } from 'vue'
import { getCommands, ApiError, Unreachable, type CommandSpec } from './api'

const commands = ref<CommandSpec[] | null>(null)
const error = ref('')
let loading: Promise<CommandSpec[]> | null = null
// Whether the read under way is quiet.
let loadingQuiet = false
// Bumped on reset: a read still under way then does not fill the list of the next sign-in.
let generation = 0

// Kept for the code only (never shown): why the last read failed without an ApiError.
const UNREACHABLE = 'The core could not be reached'

/**
 * Reads the list unless it is there already; calls made while a read is under way share it.
 * `quiet`: failing to reach the core does not show "Can't reach". Rejects as the read did. A call
 * that is not quiet joining a quiet read that could not reach the core reads once more, not
 * quietly: what failed is then shown.
 */
function load({ quiet = false }: { quiet?: boolean } = {}): Promise<CommandSpec[]> {
  if (commands.value !== null) return Promise.resolve(commands.value)
  if (loading) {
    if (quiet || !loadingQuiet) return loading
    return loading.catch((e: unknown) => {
      if (e instanceof Unreachable) return load()
      throw e
    })
  }
  const started = generation
  const read = (async () => {
    try {
      const list = await getCommands({ quiet })
      if (started === generation) {
        commands.value = list
        error.value = ''
      }
      return list
    } catch (e) {
      if (started === generation) error.value = e instanceof ApiError ? e.message : UNREACHABLE
      throw e
    } finally {
      if (started === generation) loading = null
    }
  })()
  loading = read
  loadingQuiet = quiet
  return read
}

/** The list (`null` until read), why the last read failed (`''` if it did not) and `load`. */
export function useCommands() {
  return { commands, error, load }
}

/** Forgets the list, as on signing out. */
export function resetCommands(): void {
  generation++
  commands.value = null
  error.value = ''
  loading = null
}

/**
 * The command `text` is, by the list: its name, and its arguments when there are any. `null` for
 * anything that is not a command on the list.
 */
export function parseCommand(
  text: string,
  list: readonly CommandSpec[] | null,
): { name: string; args?: string } | null {
  if (!text.startsWith('/') || !list) return null
  for (const spec of list) {
    const head = `/${spec.name}`
    if (!text.startsWith(head)) continue
    const next = text.charAt(head.length)
    if (next !== '' && !/\s/.test(next)) continue
    const args = text.slice(head.length).trim()
    return args === '' ? { name: spec.name } : { name: spec.name, args }
  }
  return null
}
