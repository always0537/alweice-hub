import { reactive } from 'vue'
import { ApiError, endTeam, moveSession, reasonOf, type SessionPlace } from './api'
import { hasWorkers, isSamePlace, sessionAt } from './teams'
import { texts } from './texts'

export interface TeamTask {
  id: number
  kind: 'move' | 'end'
  session: SessionPlace
  to: SessionPlace | null
  step: 'choose' | 'confirm' | 'failed'
  isGoing: boolean
  problems: string[]
  isPartlyDone: boolean
}

export const teamTasks = reactive({ asked: [] as TeamTask[] })
let going: TeamTask[] = []
let lastId = 0

export function resetTeamTasks(): void {
  teamTasks.asked = []
  going = []
}

function newTask(kind: TeamTask['kind'], session: SessionPlace): TeamTask {
  return reactive({
    id: ++lastId,
    kind,
    session,
    to: null,
    step: 'choose',
    isGoing: false,
    problems: [],
    isPartlyDone: false,
  })
}

function show(task: TeamTask, step: TeamTask['step']): void {
  task.step = step
  if (!teamTasks.asked.includes(task)) teamTasks.asked.push(task)
}

export function closeTask(task: TeamTask): void {
  teamTasks.asked = teamTasks.asked.filter((other) => other !== task)
}

async function send({ kind, session, to }: TeamTask): Promise<string[]> {
  const isMove = kind === 'move'
  const failed = await (isMove ? moveSession(session, to) : endTeam(session))
  const say = isMove ? texts.couldntMove : texts.couldntEnd
  return failed.map((f) => say(f.title || texts.untitledConversation, f.message))
}

export async function run(task: TeamTask): Promise<void> {
  const isSame = (other: TeamTask) =>
    other.kind === task.kind && isSamePlace(other.session, task.session)
  if (going.some(isSame)) return
  going.push(task)
  task.isGoing = true
  let problems: string[] = []
  let isPartlyDone = true
  try {
    problems = await send(task)
  } catch (e) {
    if (!(e instanceof ApiError)) return
    problems = [reasonOf(e)]
    isPartlyDone = false
  } finally {
    task.isGoing = false
    const wasReset = !going.includes(task)
    going = going.filter((other) => other !== task)
    if (wasReset) problems = []
  }
  if (problems.length === 0) return closeTask(task)
  Object.assign(task, { problems, isPartlyDone })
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

export const endTeamOf = (lead: SessionPlace): void => void run(newTask('end', lead))
