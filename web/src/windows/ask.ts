// A window that does not answer may only be frozen by the browser, not closed.

export const ANSWER_MS = 200

/** `crypto.randomUUID` is only there on https and localhost. */
export const randomId = (): string =>
  [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, '0')).join('')

export interface Loaded {
  at: number
  nonce: string
}
export const isLater = (a: Loaded, b: Loaded): boolean =>
  a.at === b.at ? a.nonce > b.nonce : a.at > b.at

export interface Talk {
  post(message: object): void
  askOthers(question: (ask: string) => object, ms?: number): Promise<boolean>
  answered(ask: string): void
  close(): void
}

export function openTalk(name: string, heard: (data: unknown) => void): Talk {
  let channel: BroadcastChannel | null = null
  try {
    if (typeof BroadcastChannel === 'function') channel = new BroadcastChannel(name)
  } catch {
  }
  if (channel) channel.onmessage = (e: MessageEvent) => heard(e.data)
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
