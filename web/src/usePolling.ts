import { onScopeDispose } from 'vue'

export function usePolling(run: () => Promise<void>, everyMs: number): () => void {
  let busy = false
  let timer: ReturnType<typeof setInterval> | undefined

  function now(): void {
    if (busy) return
    busy = true
    void run().finally(() => (busy = false))
  }

  function follow(): void {
    clearInterval(timer)
    if (document.visibilityState === 'hidden') return
    now()
    timer = setInterval(now, everyMs)
  }

  document.addEventListener('visibilitychange', follow)
  onScopeDispose(() => {
    document.removeEventListener('visibilitychange', follow)
    clearInterval(timer)
  })
  follow()
  return now
}
