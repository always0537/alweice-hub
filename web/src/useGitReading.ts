import { type ShallowRef, shallowRef, watch } from 'vue'
import { ApiError, type MachineId } from './api'
import { gitProblem, gitSupport } from './git'
import { usePolling } from './usePolling'

const EVERY_MS = 3000

export type GitAnswer<T> = { found: T } | { problem: string }

export function useGitReading<T>(
  machine: () => MachineId,
  ask: () => Promise<T>,
): Readonly<ShallowRef<GitAnswer<T> | null>> {
  const answer = shallowRef<GitAnswer<T> | null>(null)
  const support = () => gitSupport(machine())

  function show(next: GitAnswer<T>): void {
    if (JSON.stringify(next) !== JSON.stringify(answer.value)) answer.value = next
  }

  async function read(): Promise<void> {
    if (support() !== 'ok') return
    try {
      show({ found: await ask() })
    } catch (e) {
      const isFromHub = e instanceof ApiError && e.status !== 0
      if (isFromHub) show({ problem: gitProblem(machine(), e) })
    }
  }

  const readNow = usePolling(read, EVERY_MS)
  watch(support, readNow)
  return answer
}
