// How the windows of this address ask each other something: a question goes out on a
// BroadcastChannel with a number of its own, and whoever it concerns answers with that number. A
// window that does not answer in time is taken for closed, though the browser may only have frozen
// it. What the messages look like is up to each channel's owner.

/** How long the other windows have to answer. */
export const ANSWER_MS = 200

/** 16 random bytes in hex; `crypto.randomUUID` is only there on https and localhost. */
export const randomId = (): string =>
  [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, '0')).join('')

/** When a page was loaded; `nonce` tells apart two loaded at the same time. */
export interface Loaded {
  at: number
  nonce: string
}
export const isLater = (a: Loaded, b: Loaded): boolean =>
  a.at === b.at ? a.nonce > b.nonce : a.at > b.at

export interface Talk {
  post(message: object): void
  /** Whether another window answers within `ms`. Without BroadcastChannel none does. */
  askOthers(question: (ask: string) => object, ms?: number): Promise<boolean>
  /** Question `ask` was answered: called by whoever hears the answer. */
  answered(ask: string): void
  /** What was still asked counts as not answered, once its time is up. */
  close(): void
}

/** `heard` gets what the other windows post, which may be anything: older pages post here too. */
export function openTalk(name: string, heard: (data: unknown) => void): Talk {
  let channel: BroadcastChannel | null = null
  try {
    if (typeof BroadcastChannel === 'function') channel = new BroadcastChannel(name)
  } catch {
    // The browser refuses it here: as without one.
  }
  if (channel) channel.onmessage = (e: MessageEvent) => heard(e.data)
  /** The questions waiting for an answer, by number. */
  const asking = new Map<string, (answered: boolean) => void>()
  return {
    post: (message) => channel?.postMessage(message),
    askOthers(question, ms = ANSWER_MS) {
      const to = channel
      if (to === null) return Promise.resolve(false)
      const ask = randomId()
      return new Promise((resolve) => {
        const end = (answered: boolean) => {
          clearTimeout(timer)
          asking.delete(ask)
          resolve(answered)
        }
        const timer = setTimeout(() => end(false), ms)
        asking.set(ask, end)
        to.postMessage(question(ask))
      })
    },
    answered: (ask) => asking.get(ask)?.(true),
    close() {
      channel?.close()
      channel = null
      asking.clear()
    },
  }
}
