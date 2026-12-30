import { reactive } from 'vue'
import { ApiError, type MachineId, Unreachable } from './api'
import { putLarge, readRaw } from './files/api'
import { machineOf } from './machines'
import { fileNameOf } from './messageFiles'
import { preparePicture } from './pictureFile'
import { texts } from './texts'

export const MAX_PICTURES = 5

export interface PictureOnMachine {
  machine: MachineId
  path: string
}

export interface PendingPicture {
  key: number
  name: string
  from: PictureOnMachine | null
  state: 'adding' | 'ready' | 'failed'
  content: Blob | null
  preview: string | null
  id: string | null
  error: string
  retryable: boolean
}

const pending = reactive(new Map<string, PendingPicture[]>())
let lastKey = 0
// Made ready one at a time: opening several photos at once can take more memory than a phone has.
let preparing: Promise<unknown> = Promise.resolve()

export const takesPictures = (m: MachineId): boolean =>
  m === 'local' || (machineOf(m)?.features?.includes('send-pictures') ?? false)

export const pendingPictures = (conversation: string): readonly PendingPicture[] =>
  pending.get(conversation) ?? []

const isPending = (p: PendingPicture) => [...pending.values()].some((list) => list.includes(p))

export function addPictures(
  conversation: string,
  m: MachineId,
  files: (File | PictureOnMachine)[],
): boolean {
  const room = MAX_PICTURES - pendingPictures(conversation).length
  for (const file of files.slice(0, room)) {
    const p: PendingPicture = reactive({
      key: ++lastKey,
      name: file instanceof File ? file.name : fileNameOf(file.path),
      from: file instanceof File ? null : file,
      state: 'adding',
      content: null,
      preview: null,
      id: null,
      error: '',
      retryable: false,
    })
    const list = pending.get(conversation)
    if (list) list.push(p)
    else pending.set(conversation, [p])
    if (file instanceof File) void prepare(m, p, file)
    else void read(m, p, file)
  }
  return files.length > room
}

async function read(m: MachineId, p: PendingPicture, from: PictureOnMachine) {
  p.state = 'adding'
  let file: File
  try {
    file = new File([await readRaw(from.machine, from.path)], p.name)
  } catch (e) {
    fail(p, e instanceof ApiError ? e.message : texts.cantReachShort)
    return
  }
  await prepare(m, p, file)
}

async function prepare(m: MachineId, p: PendingPicture, file: File) {
  const mine = preparing.then(() => (isPending(p) ? preparePicture(file) : null))
  preparing = mine.catch(() => {})
  try {
    const content = await mine
    if (content === null || !isPending(p)) return
    p.content = content
    p.preview = URL.createObjectURL(content)
  } catch {
    p.state = 'failed'
    p.error = texts.pictureNotOpenable(p.name)
    return
  }
  await upload(m, p)
}

async function send(m: MachineId, content: Blob): Promise<string> {
  const put = async () =>
    ((await putLarge(m, '/api/attachments', content)) as { id: string }).id
  try {
    return await put()
  } catch (e) {
    if (e instanceof ApiError && e.code === 'MACHINE_UNREACHABLE') return put()
    throw e
  }
}

async function upload(m: MachineId, p: PendingPicture) {
  p.state = 'adding'
  try {
    p.id = await send(m, p.content!)
    p.state = 'ready'
  } catch (e) {
    fail(p, e instanceof ApiError ? e.message : texts.cantReachShort)
    if (!(e instanceof ApiError || e instanceof Unreachable)) throw e
  }
}

function fail(p: PendingPicture, reason: string) {
  p.state = 'failed'
  p.error = texts.couldntAddPicture(p.name, reason)
  p.retryable = true
}

export function retryPicture(m: MachineId, p: PendingPicture): void {
  if (p.state !== 'failed' || !p.retryable) return
  if (p.content === null && p.from) void read(m, p, p.from)
  else void upload(m, p)
}

export function picturesGone(pictures: readonly PendingPicture[]): void {
  for (const p of pictures) fail(p, texts.sentPictureGone)
}

export function removePictures(conversation: string, pictures: readonly PendingPicture[]): void {
  const left: PendingPicture[] = []
  for (const p of pendingPictures(conversation)) {
    if (!pictures.includes(p)) left.push(p)
    else if (p.preview !== null) URL.revokeObjectURL(p.preview)
  }
  if (left.length > 0) pending.set(conversation, left)
  else pending.delete(conversation)
}

export function movePictures(from: string, to: string): void {
  const list = pending.get(from)
  if (!list) return
  pending.set(to, list)
  pending.delete(from)
}

export function clearPendingPictures(): void {
  for (const [conversation, pictures] of [...pending]) removePictures(conversation, pictures)
}
