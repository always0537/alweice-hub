import type { Schedule } from './api'
import { momentText } from './scheduleTimes'
import { texts } from './texts'

export function nextText({ paused, nextAt }: Schedule, nowMs: number): string {
  if (paused !== null) return texts.schedulePaused
  return nextAt === null ? '' : momentText(nextAt, nowMs)
}

export function nextOfFirst([first, ...others]: Schedule[], nowMs: number): string {
  if (first === undefined) return ''
  const more = others.length > 0 ? `+${others.length}` : ''
  return [nextText(first, nowMs), more].filter(Boolean).join(' ')
}

export const nowText = ({ now }: Schedule): string | null =>
  now === null ? null : texts.scheduleNow[now]

export interface Result {
  text: string
  isFailure: boolean
}

export function lastResult({ lastRun, lastCheck }: Schedule): Result {
  const isCheckNewer = lastCheck !== null && lastCheck.at > (lastRun?.at ?? 0)
  if (isCheckNewer && lastCheck.state !== 'work') {
    return { text: texts.scheduleCheck[lastCheck.state], isFailure: lastCheck.state === 'failed' }
  }
  if (lastRun === null) return { text: texts.scheduleNotYet, isFailure: false }
  return { text: texts.scheduleRun[lastRun.state], isFailure: lastRun.state === 'failed' }
}
