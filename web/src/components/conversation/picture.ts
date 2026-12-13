// The rules of a picture's frame (PRD-24 I5), apart from the DOM so they can be tested alone:
// the token a frame is mounted with, which messages from the frame count, when the frame's page
// navigated away, and how its height follows what the page reports. The picture card only wires
// them to its iframes.
//
// A frame's messages are untrusted: only the frame itself (`event.source`) with
// `type: "alweice-picture"` counts, `ready` only with this mount's token, `height` only as a
// finite number. A message can only change the height, mark the frame ready or close the
// enlarged view; nothing is ever passed on to the agent (PRD-24 decision 5).

/** The lowest height a picture's frame gets (PRD-24 decision 8). */
export const MIN_HEIGHT_PX = 80
/** The highest, as a part of the conversation's scrolling area (PRD-24 decision 8). */
export const MAX_HEIGHT_PART = 0.8
/** The blank placeholder's height while the picture is checked and drawn (this SPEC's choice). */
export const PLACEHOLDER_PX = 160
/** How long after the frame's `load` and ping its `ready` may come before it counts as navigated. */
export const READY_WAIT_MS = 300
/** At most this many heights are applied per second; of the rest only the last is kept. */
export const HEIGHTS_PER_SECOND = 20
/** This many growths in a row by the same amount is a page growing with its frame. */
export const GROWTH_LOOP_STEPS = 10
/** How far apart two growths may be and still count as the same amount. */
export const GROWTH_TOLERANCE_PX = 2

const TOKEN_LENGTH = 32
const TOKEN_CHARS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789'

/** A new token for one mount of a frame: 32 letters and digits from `crypto.getRandomValues`. */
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

/** A message from a frame that counts. */
export type PictureMessage = { kind: 'ready' } | { kind: 'height'; value: number } | { kind: 'escape' }

/**
 * What a `message` event says, when it comes from `frame` (the iframe's `contentWindow`) and is
 * one of I5's messages for this mount (`token`); `null` for anything else.
 */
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

/** Whether a message closes the view it came from: Escape, and only in the enlarged view. */
export function closesView(message: PictureMessage | null, enlarged: boolean): boolean {
  return enlarged && message?.kind === 'escape'
}

/**
 * When a message came in to the card (`performance.now()` time), for the 300ms wait (PRD-24
 * decision 22, PRD-26 decision 11): the event's `timeStamp` when the browser gives a usable one,
 * otherwise `now`, the time it is handled. In Chromium a `postMessage` event's `timeStamp` is
 * when it was posted, so a `ready` that came in time still counts when the card's main thread
 * was busy (another picture's page drawing on the same thread) and handles it late. A browser
 * whose `timeStamp` is missing, not on the `performance.now()` clock (later than `now`) or not
 * positive is judged as before, by when the message is handled.
 */
export function arrivedAt(timeStamp: unknown, now: number): number {
  const usable =
    typeof timeStamp === 'number' && Number.isFinite(timeStamp) && timeStamp > 0 && timeStamp <= now
  return usable ? timeStamp : now
}

/**
 * What the card sends the frame's page (`contentWindow`, target origin `"*"`) after each of the
 * frame's `load` events; the page's script answers with this mount's `ready`.
 */
export const PING = Object.freeze({ type: 'alweice-picture-ping' })

/**
 * Whether a frame's page navigated away (PRD-24 decision 22, I5): after the frame's `load` the
 * card pings the page (PING), and no `ready` within READY_WAIT_MS of that `load`, or a second
 * `load` of the same frame, is a navigation. A `ready` that came before the `load` does not
 * count: a page can send it and navigate at once (`<meta http-equiv=refresh content=0>`, a
 * synchronous navigation in `<head>`), and the frame then fires its only `load` for the page it
 * went to, which does not answer the ping. Once navigated it stays so. A `ready` counts by when
 * it came in to the card (`arrivedAt`), not by when the card got round to handling it.
 */
export class NavigationWatch {
  private loads = 0
  private loadedAt = 0
  private ready = false
  private navigated = false

  onLoad(now: number): void {
    this.loads += 1
    this.loadedAt = now
    this.ready = false
  }

  /**
   * This mount's `ready` came (`readMessage` checked the token) at `at` (`arrivedAt`). Whether
   * it counts: only after the frame's first `load` (handled before it) and before it navigated,
   * judged at `at`.
   */
  onReady(at: number): boolean {
    if (this.check(at) === 'navigated' || this.loads !== 1) return false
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

  /** When `check` should run next to see a `ready` that did not come; `null` when not needed. */
  deadline(): number | null {
    return this.loads === 1 && !this.ready && !this.navigated
      ? this.loadedAt + READY_WAIT_MS
      : null
  }
}

/**
 * The height a frame gets from the heights its page reports (after Orca's
 * `native-chat-visual-height-governor.ts`):
 * - kept between MIN_HEIGHT_PX and `max()` (the enlarged view has no upper limit);
 * - at most HEIGHTS_PER_SECOND applied in any second; past that only the last one offered is
 *   kept, to be applied at `due()` by `flush()`;
 * - a page that grew GROWTH_LOOP_STEPS times in a row, each time by the same amount (within
 *   GROWTH_TOLERANCE_PX), is growing with its frame (`100vh` and the like): the frame stays at the
 *   height it has, and no growth is applied after that; getting lower still is.
 */
export class HeightGovernor {
  /** The height applied last; `null` before the first. */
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

  /** The height to apply now for a reported `height`, or `null` when none is. */
  offer(height: number): number | null {
    this.watchGrowth(height)
    let next = Math.max(MIN_HEIGHT_PX, Math.min(Math.round(height), this.max()))
    if (this.frozen && this.applied !== null && next > this.applied) {
      // A page growing with its frame: it stays where it is (a lower height is still applied).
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

  /** When the height kept back may be applied (`flush`); `null` when none is kept back. */
  due(): number | null {
    if (this.pending === null) return null
    return this.times.length < HEIGHTS_PER_SECOND ? this.now() : this.times[0] + 1000
  }

  /** The height kept back, when it may be applied now; `null` otherwise. */
  flush(): number | null {
    if (this.pending === null || !this.allowed()) return null
    const next = this.pending
    this.pending = null
    return this.apply(next)
  }

  /** Whether the page was found growing with its frame. */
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
    // Each growth is compared with the first of the run, so a slow drift does not count.
    if (this.step !== null && Math.abs(grew - this.step) <= GROWTH_TOLERANCE_PX) this.growths += 1
    else {
      this.growths = 1
      this.step = grew
    }
    if (this.growths >= GROWTH_LOOP_STEPS) this.frozen = true
  }
}
