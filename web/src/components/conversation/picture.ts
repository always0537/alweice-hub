// A frame's messages are untrusted: only the frame itself (`event.source`) counts, `ready` only
// with this mount's token, and nothing in them is ever passed on to the agent.

export const MIN_HEIGHT_PX = 80
export const MAX_HEIGHT_PART = 0.8
export const PLACEHOLDER_PX = 160
export const READY_WAIT_MS = 3000
export const SLOW_LOAD_MS = 10_000
export const ASK_AGAIN_MS = 1000
export const LOADING_TEXT_MS = 1000
export const HEIGHTS_PER_SECOND = 20
export const GROWTH_LOOP_STEPS = 10
export const GROWTH_TOLERANCE_PX = 2

const TOKEN_LENGTH = 32
const TOKEN_CHARS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789'

export function newToken(): string {
  let token = ''
  const bytes = new Uint8Array(TOKEN_LENGTH * 2)
  while (token.length < TOKEN_LENGTH) {
    crypto.getRandomValues(bytes)
    for (const b of bytes) {
      // 248 = 4 × 62: taking only bytes below it keeps every character equally likely.
      if (b < 248 && token.length < TOKEN_LENGTH) token += TOKEN_CHARS[b % TOKEN_CHARS.length]
    }
  }
  return token
}

export type PictureMessage = { kind: 'ready' } | { kind: 'height'; value: number } | { kind: 'escape' }

export function readMessage(
  event: { source: unknown; data: unknown },
  frame: unknown,
  token: string,
): PictureMessage | null {
  if (frame == null || event.source !== frame) return null
  const data = event.data
  if (typeof data !== 'object' || data === null) return null
  const m = data as Record<string, unknown>
  if (m.type !== 'alweice-picture') return null
  if ('ready' in m) return m.ready === token ? { kind: 'ready' } : null
  if ('height' in m) {
    const value = m.height
    return typeof value === 'number' && Number.isFinite(value) ? { kind: 'height', value } : null
  }
  if (m.key === 'Escape') return { kind: 'escape' }
  return null
}

export function closesView(message: PictureMessage | null, enlarged: boolean): boolean {
  return enlarged && message?.kind === 'escape'
}

/**
 * In Chromium a `postMessage` event's `timeStamp` is when it was posted, also when it is handled
 * late. Elsewhere it may be missing or not on the `performance.now()` clock: then `now` counts.
 */
export function arrivedAt(timeStamp: unknown, now: number): number {
  const usable =
    typeof timeStamp === 'number' && Number.isFinite(timeStamp) && timeStamp > 0 && timeStamp <= now
  return usable ? timeStamp : now
}

export const PING = Object.freeze({ type: 'alweice-picture-ping' })

/**
 * A `ready` before the `load` counts only as the answer to a question: a page can send one and
 * navigate at once (meta refresh, a script in `<head>`), and the only `load` is then that of the
 * page it went to.
 */
export class NavigationWatch {
  private loads = 0
  private loadedAt = 0
  private askedAt: number | null = null
  private ready = false
  private navigated = false

  onAsk(now: number): void {
    this.askedAt ??= now
  }

  onLoad(now: number): void {
    this.loads += 1
    this.loadedAt = now
    this.ready = false
  }

  onReady(at: number): boolean {
    if (this.check(at) === 'navigated') return false
    if (this.loads === 0 && (this.askedAt === null || at < this.askedAt)) return false
    this.ready = true
    return true
  }

  check(now: number): 'ok' | 'navigated' {
    if (!this.navigated) {
      this.navigated =
        this.loads >= 2 ||
        (this.loads === 1 && !this.ready && now - this.loadedAt >= READY_WAIT_MS)
    }
    return this.navigated ? 'navigated' : 'ok'
  }

  deadline(): number | null {
    return this.loads === 1 && !this.ready && !this.navigated
      ? this.loadedAt + READY_WAIT_MS
      : null
  }
}

/** A page sized with `100vh` and the like grows with its frame, without end if not stopped. */
export class HeightGovernor {
  private applied: number | null = null
  private times: number[] = []
  private pending: number | null = null
  private previous: number | null = null
  private step: number | null = null
  private growths = 0
  private frozen = false

  constructor(
    private readonly max: () => number,
    private readonly now: () => number,
  ) {}

  offer(height: number): number | null {
    this.watchGrowth(height)
    let next = Math.max(MIN_HEIGHT_PX, Math.min(Math.round(height), this.max()))
    if (this.frozen && this.applied !== null && next > this.applied) {
      this.pending = null
      return null
    }
    if (!this.allowed()) {
      this.pending = next
      return null
    }
    this.pending = null
    return this.apply(next)
  }

  due(): number | null {
    if (this.pending === null) return null
    return this.times.length < HEIGHTS_PER_SECOND ? this.now() : this.times[0] + 1000
  }

  flush(): number | null {
    if (this.pending === null || !this.allowed()) return null
    const next = this.pending
    this.pending = null
    return this.apply(next)
  }

  get stopped(): boolean {
    return this.frozen
  }

  private allowed(): boolean {
    const now = this.now()
    this.times = this.times.filter((t) => now - t < 1000)
    return this.times.length < HEIGHTS_PER_SECOND
  }

  private apply(next: number): number | null {
    if (next === this.applied) return null
    this.applied = next
    this.times.push(this.now())
    return next
  }

  private watchGrowth(height: number): void {
    const before = this.previous
    this.previous = height
    if (before === null) return
    const grew = height - before
    if (grew <= 0) {
      this.growths = 0
      this.step = null
      return
    }
    if (this.step !== null && Math.abs(grew - this.step) <= GROWTH_TOLERANCE_PX) this.growths += 1
    else {
      this.growths = 1
      this.step = grew
    }
    if (this.growths >= GROWTH_LOOP_STEPS) this.frozen = true
  }
}
