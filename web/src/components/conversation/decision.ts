import type { Item } from '../../api'
import { texts } from '../../texts'

const PERMISSIONS: readonly string[] = ['Lead allowed', 'Lead denied']

export function leadDecision({
  by,
  label,
  title,
}: Extract<Item, { type: 'request' }>): { text: string; about: string | null } | null {
  if (by !== 'lead' || label === null) return null
  if (PERMISSIONS.includes(label)) return { text: texts.leadDecided(label, title), about: null }
  return { text: label, about: title }
}
