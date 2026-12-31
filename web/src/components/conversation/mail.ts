import type { Mail, Report } from '../../api'
import { sourceOf } from '../../mail'
import { texts } from '../../texts'

export interface MailLines {
  source: string
  status: string | null
  said: string[]
}

function stateText(report: Report): string | null {
  switch (report.state) {
    case 'done':
      return texts.reportDone
    case 'failed':
      return report.reason === 'quota'
        ? texts.reportUsageLimit
        : texts.reportFailed(report.reason ?? '')
    case 'stopped':
      return texts.reportStopped
    case 'ended':
      return texts.reportEnded
    case 'asks':
      return report.request ? texts.reportAsks(report.request.title) : null
    case 'reminder':
      return report.request ? texts.reportStillWaiting(report.request.title) : null
    case 'joined':
      return texts.reportJoined
    case 'left':
      return report.how === 'removed' ? texts.reportRemoved : texts.reportLeft
    case 'answered':
      return report.label === undefined ? texts.cancelled : texts.reportAnswered(report.label)
    default:
      return null
  }
}

function statusOf(mail: Mail): string | null {
  const report = mail.kind === 'report' ? mail.report : undefined
  const state = report ? stateText(report) : null
  if (!report?.background || state === null) return state
  return `${state} · ${texts.reportBackground(report.background)}`
}

export function mailLines(mail: Mail): MailLines {
  const { agent, machine } = mail.from
  const title = mail.from.title.trim() || texts.untitledConversation
  const status = statusOf(mail)
  if (status !== null) {
    const said = (mail.report?.userSaid ?? []).map(texts.toldWorker)
    return { source: texts.reportAbout(title, agent, machine), status, said }
  }
  const from =
    mail.kind === 'task' ? texts.taskFrom : mail.kind === 'lead' ? texts.leadFrom : null
  return { source: from ? from(title, agent, machine) : sourceOf(mail), status, said: [] }
}

export function showsMailText(mail: Mail, text: string): boolean {
  return text !== '' || statusOf(mail) === null
}

export function mailSegments(mail: Mail, text: string): string[] {
  const { status, said } = mailLines(mail)
  return [
    ...(status === null ? [] : [status]),
    ...said,
    ...(showsMailText(mail, text) ? [text] : []),
  ]
}
