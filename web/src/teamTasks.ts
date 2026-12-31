import { reactive } from 'vue'
import {
  ApiError,
  endTeam,
  moveSession,
  reasonOf,
  takeOverTeam,
  TeamUnreachable,
  type SessionPlace,
  type TeamFailure,
} from './api'
import { replaceStartedTeam } from './sessions'
import { hasWorkers, isSamePlace, sessionAt } from './teams'
import { texts } from './texts'

export interface TeamTask {
  id: number
  kind: 'move' | 'end' | 'takeOver'
  session: SessionPlace
  to: SessionPlace | null
  step: 'choose' | 'confirm' | 'failed'
  isGoing: boolean
  refusal: string
  failed: TeamFailure[]
}

export const teamTasks = reactive({ asked: [] as TeamTask[] })
let going: TeamTask[] = []
let waiting: TeamTask[] = []
let lastId = 0

export function resetTeamTasks(): void {
  teamTasks.asked = []
  going = []
  waiting = []
}

function newTask(kind: TeamTask['kind'], session: SessionPlace): TeamTask {
  return reactive({
    id: ++lastId,
    kind,
    session,
    to: null,
    step: 'choose',
    isGoing: false,
    refusal: '',
    failed: [],
  })
}

function show(task: TeamTask, step: TeamTask['step']): void {
  task.step = step
  if (!teamTasks.asked.includes(task)) teamTasks.asked.push(task)
}

export function closeTask(task: TeamTask): void {
  teamTasks.asked = teamTasks.asked.filter((other) => other !== task)
}

function send({ kind, session, to }: TeamTask): Promise<TeamFailure[]> {
  switch (kind) {
    case 'move':
      return moveSession(session, to)
    case 'end':
      return endTeam(session)
    case 'takeOver':
      return replaceStartedTeam(session.machine, () => takeOverTeam(session, false))
  }
}

function stopGoing(task: TeamTask): boolean {
  const wasGoing = going.includes(task)
  going = going.filter((other) => other !== task)
  task.isGoing = false
  return wasGoing
}

const isOfSame = (a: TeamTask) => (b: TeamTask) =>
  a.kind === b.kind && isSamePlace(a.session, b.session)

const hasSameTarget = (a: TeamTask, b: TeamTask) =>
  a.to === null || b.to === null ? a.to === b.to : isSamePlace(a.to, b.to)

export async function run(task: TeamTask): Promise<void> {
  const last = [...waiting, ...going].find(isOfSame(task))
  if (last && hasSameTarget(last, task)) return
  task.isGoing = true
  if (last) {
    waiting = [...waiting.filter((other) => !isOfSame(task)(other)), task]
    return
  }
  going.push(task)
  await finish(task)
  const next = waiting.find(isOfSame(task))
  if (!next) return
  waiting = waiting.filter((other) => other !== next)
  await run(next)
}

async function finish(task: TeamTask): Promise<void> {
  let failed: TeamFailure[] = []
  let refusal = ''
  try {
    failed = await send(task)
  } catch (e) {
    if (e instanceof TeamUnreachable) refusal = texts.cantReachTeam(e.members)
    else if (e instanceof ApiError) refusal = reasonOf(e)
    else return void stopGoing(task)
  }
  if (!stopGoing(task)) return
  const isReplaced = waiting.some(isOfSame(task))
  if (isReplaced || (failed.length === 0 && refusal === '')) return closeTask(task)
  Object.assign(task, { failed, refusal })
  show(task, 'failed')
}

export function moveTo(task: TeamTask, to: SessionPlace): void {
  if (task.isGoing) return
  task.to = to
  const moved = sessionAt(task.session)
  if (moved !== null && hasWorkers(moved)) show(task, 'confirm')
  else void run(task)
}

export const askWhereToMove = (session: SessionPlace): void =>
  show(newTask('move', session), 'choose')

export const joinTeam = (session: SessionPlace, lead: SessionPlace): void =>
  moveTo(newTask('move', session), lead)

export const leaveTeam = (session: SessionPlace): void => void run(newTask('move', session))

export function showNotTaken(session: SessionPlace, failed: TeamFailure[]): void {
  const task = newTask('takeOver', session)
  task.failed = failed
  show(task, 'failed')
}

export const endTeamOf = (lead: SessionPlace): void => void run(newTask('end', lead))
