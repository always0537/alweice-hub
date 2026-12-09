// How long ago something changed, as a sidebar card shows it. Days are the browser's own: "today"
// and "yesterday" follow its time zone.
import { texts } from './texts'

/**
 * `updatedAt` (unix seconds) relative to `nowMs`: under a minute "just now", under an hour
 * "5m ago", earlier today "3h ago", then "yesterday", and before that the month and day ("12/3").
 */
export function ago(updatedAt: number, nowMs: number): string {
  const ms = updatedAt * 1000
  const sec = Math.max(0, (nowMs - ms) / 1000)
  if (sec < 60) return texts.justNow
  if (sec < 3600) return texts.minutesAgo(Math.floor(sec / 60))
  const date = new Date(ms)
  const day = new Date(nowMs)
  if (date.toDateString() === day.toDateString()) return texts.hoursAgo(Math.floor(sec / 3600))
  day.setDate(day.getDate() - 1)
  if (date.toDateString() === day.toDateString()) return texts.yesterday
  return date.toLocaleDateString('en-US', { month: 'numeric', day: 'numeric' })
}
