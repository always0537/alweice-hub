import type { HubNews, Mail } from './api'
import { texts } from './texts'

function wordsOfHub(news: HubNews | undefined): string {
  const goOn = news?.idle ? texts.hubAskedToCheckSchedules : texts.hubAskedToGoOn
  switch (news?.event) {
    case 'stop':
      return texts.hubAsksToStop
    case 'updated':
      return `${texts.hubUpdated(news.version ?? '')} ${goOn}`
    case 'restarted':
      return `${texts.hubRestarted} ${goOn}`
    case 'not_updated':
      return `${texts.hubNotUpdated} ${goOn}`
    default:
      return texts.hubMessage
  }
}

export function shownText({ text, mail }: { text: string; mail?: Mail }): string {
  return mail?.kind === 'hub' ? wordsOfHub(mail.hub) : text
}

export function sourceOf({ kind, from }: Mail): string {
  if (kind === 'hub') return texts.mailFromHub(from.machine)
  if (kind === 'schedule') return texts.mailFromSchedule(from.title)
  return texts.mailFrom(from.title.trim() || texts.untitledConversation, from.agent, from.machine)
}
