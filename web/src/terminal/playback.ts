import type { Xterm } from './xterm'

export interface ScreenStart {
  cols: number
  rows: number
  mine: boolean
}

export interface PlaybackEvents {
  start(screen: ScreenStart): void
  end(): void
  written(bytes: number): void
}

export interface Playback {
  start(screen: ScreenStart): void
  output(data: Uint8Array): void
  end(): void
  isDrawing(): boolean
  stop(): void
}

export function playInto(xterm: Pick<Xterm, 'write'>, on: PlaybackEvents): Playback {
  let held: (() => void)[] | null = null
  let drawings = 0
  let isStopped = false

  function inTurn(step: () => void): void {
    if (held) held.push(step)
    else step()
  }

  function onceAllIsWritten(act: () => void): void {
    inTurn(() => {
      const later: (() => void)[] = []
      held = later
      xterm.write('', () => {
        if (isStopped) return
        held = null
        act()
        later.forEach(inTurn)
      })
    })
  }

  return {
    start(screen) {
      drawings++
      onceAllIsWritten(() => on.start(screen))
    },
    output(data) {
      inTurn(() =>
        xterm.write(data, () => {
          if (!isStopped) on.written(data.length)
        }),
      )
    },
    end() {
      onceAllIsWritten(() => {
        drawings--
        on.end()
      })
    },
    isDrawing: () => drawings > 0,
    stop() {
      isStopped = true
      held = null
    },
  }
}
