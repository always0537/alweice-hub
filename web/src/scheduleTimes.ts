import type { Schedule } from './api'
import { texts } from './texts'

const DAY_MS = 86_400_000
const NUMBER = /^\d+$/
const WEEKDAY_LIST = /^[0-7](,[0-7])*$/

const twoDigits = (n: number | string) => String(n).padStart(2, '0')

const dayText = (date: Date) =>
  date.toLocaleDateString('en-US', { month: 'short', day: 'numeric' })

const clockText = (date: Date) => `${twoDigits(date.getHours())}:${twoDigits(date.getMinutes())}`

const dayNumber = (date: Date) =>
  Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) / DAY_MS

export function momentText(at: number, nowMs: number): string {
  const date = new Date(at * 1000)
  const days = dayNumber(date) - dayNumber(new Date(nowMs))
  if (days === 0) return clockText(date)
  const isThisWeek = days > 0 && days < 7
  const day = isThisWeek ? date.toLocaleDateString('en-US', { weekday: 'short' }) : dayText(date)
  return `${day} ${clockText(date)}`
}

function weekdaysIn(field: string): number[] {
  const days = new Set(field.split(',').map((day) => Number(day) % 7))
  const fromMonday = (day: number) => (day + 6) % 7
  return [...days].sort((a, b) => fromMonday(a) - fromMonday(b))
}

function minutesText(minute: string): string | null {
  if (minute === '*') return texts.everyMinute
  if (NUMBER.test(minute)) {
    return Number(minute) === 0 ? texts.everyHour : texts.everyHourAt(twoDigits(minute))
  }
  const step = Number(/^\*\/(\d+)$/.exec(minute)?.[1] ?? 0)
  if (step === 0 || 60 % step !== 0) return null
  return step === 1 ? texts.everyMinute : texts.everyMinutes(step)
}

function daysText(dayOfMonth: string, weekday: string, time: string): string | null {
  if (dayOfMonth === '*' && weekday === '*') return texts.everyDayAt(time)
  if (dayOfMonth === '*' && weekday === '1-5') return texts.weekdaysAt(time)
  if (dayOfMonth === '*' && WEEKDAY_LIST.test(weekday)) {
    return texts.everyWeekdayAt(weekdaysIn(weekday), time)
  }
  if (NUMBER.test(dayOfMonth) && weekday === '*') return texts.everyMonthAt(Number(dayOfMonth), time)
  return null
}

function cronText(cron: string): string {
  const [minute = '', hour = '', dayOfMonth = '', month, weekday = ''] = cron.trim().split(/\s+/)
  if (month !== '*') return cron
  const isEveryHour = hour === '*' && dayOfMonth === '*' && weekday === '*'
  if (isEveryHour) return minutesText(minute) ?? cron
  if (!NUMBER.test(minute) || !NUMBER.test(hour)) return cron
  return daysText(dayOfMonth, weekday, `${twoDigits(hour)}:${twoDigits(minute)}`) ?? cron
}

export function whenText({ cron, at }: Pick<Schedule, 'cron' | 'at'>): string {
  if (at === null) return cronText(cron ?? '')
  const [day, time = ''] = at.split('T')
  return texts.onceAt(dayText(new Date(`${day}T12:00`)), time)
}
