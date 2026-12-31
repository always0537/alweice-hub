import { computed, onScopeDispose, ref, watch } from 'vue'
import type { MachineId } from './api'
import { panelReady } from './files/panel'
import { fetchRemote } from './git'
import { conversationInGit, currentConversation, gitFolderOf } from './gitFolder'
import { detached } from './windows/me'
import { isViewShown } from './workspace/rightView'

const PULLS_EVERY_MS = 60_000
const EVERY_MS = 300_000

type Why = 'tick' | 'opened'

const listeners = new Set<(why: Why) => void>()

export function onRemoteTick(run: (why: Why) => void): () => void {
  listeners.add(run)
  return () => {
    listeners.delete(run)
  }
}

const fetching = new Set<string>()

async function fetchOnce(machine: MachineId, folder: string): Promise<void> {
  const key = `${machine}\u0000${folder}`
  if (fetching.has(key)) return
  fetching.add(key)
  await fetchRemote(machine, folder).catch(() => {})
  fetching.delete(key)
}

export function startRemoteClock(): void {
  const isPageVisible = ref(true)
  const look = () => (isPageVisible.value = document.visibilityState !== 'hidden')
  look()
  document.addEventListener('visibilitychange', look)
  const isRunning = computed(() => panelReady() && !detached.value)
  const everyMs = computed(() =>
    isViewShown('pulls') && isPageVisible.value ? PULLS_EVERY_MS : EVERY_MS,
  )
  const at = computed(() =>
    gitFolderOf(isViewShown('git') ? conversationInGit.value : currentConversation.value),
  )
  const opened = computed(() => {
    if (isViewShown('pulls')) return 'pulls'
    if (!isViewShown('git')) return null
    const seen = conversationInGit.value
    return seen === null ? 'git' : `git ${seen.machine}/${seen.id}`
  })

  let timer: ReturnType<typeof setTimeout> | undefined
  let lastRun = 0
  let isFetchOwed = false

  function fetchOwed(): void {
    if (!isFetchOwed || !isRunning.value || at.value.state === 'waiting') return
    isFetchOwed = false
    if (at.value.state === 'found') void fetchOnce(at.value.machine, at.value.folder)
  }

  function schedule(): void {
    clearTimeout(timer)
    if (!isRunning.value) return
    timer = setTimeout(() => run('tick'), Math.max(0, lastRun + everyMs.value - Date.now()))
  }

  function run(why: Why): void {
    lastRun = Date.now()
    schedule()
    isFetchOwed = true
    fetchOwed()
    for (const listener of [...listeners]) listener(why)
  }

  watch(
    isRunning,
    (now) => {
      if (now) run('tick')
      else schedule()
    },
    { immediate: true },
  )
  watch(opened, (now) => {
    if (now !== null && isRunning.value) run('opened')
  })
  watch(everyMs, schedule)
  watch(at, fetchOwed)
  onScopeDispose(() => {
    document.removeEventListener('visibilitychange', look)
    clearTimeout(timer)
  })
}
