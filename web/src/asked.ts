import type { Request } from './api'

export function asked(request: Request): string {
  const texts = (request.questions ?? []).map((q) => q.text)
  if (request.kind !== 'question' || texts.every((text) => text.trim() === '')) return request.title
  return texts.length === 1 ? texts[0]! : texts.map((text, i) => `${i + 1}. ${text}`).join('\n')
}
