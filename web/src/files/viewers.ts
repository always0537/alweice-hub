import type { Component } from 'vue'
import type { MachineId } from '../api'

export type ViewerKind = 'text' | 'markdown' | 'image' | 'html' | 'other'

export interface ViewerProps {
  machine: MachineId
  path: string
  line?: number
  version: number
}

export const IMAGE_EXTENSIONS: readonly string[] = [
  'png',
  'jpg',
  'jpeg',
  'gif',
  'webp',
  'svg',
  'bmp',
  'ico',
]

const viewers = new Map<ViewerKind, Component>()

export function registerViewer(kind: ViewerKind, component: Component): void {
  viewers.set(kind, component)
}

export function viewerFor(kind: ViewerKind): Component {
  const own = viewers.get(kind)
  if (own) return own
  const fallback: ViewerKind = kind === 'markdown' || kind === 'html' ? 'text' : 'other'
  const found = viewers.get(fallback)
  if (!found) throw new Error(`no viewer registered for ${fallback}`)
  return found
}

function extensionOf(name: string): string | null {
  const dot = name.lastIndexOf('.')
  return dot <= 0 ? null : name.slice(dot + 1).toLowerCase()
}

export function viewerKindOf(path: string, chunkKind: 'text' | 'binary'): ViewerKind {
  const name = path.split(/[\\/]/).filter((n) => n !== '').at(-1) ?? path
  const ext = extensionOf(name)
  if (ext !== null && IMAGE_EXTENSIONS.includes(ext)) return 'image'
  if (chunkKind === 'binary') return 'other'
  if (ext === 'md' || ext === 'markdown') return 'markdown'
  if (ext === 'html' || ext === 'htm') return 'html'
  return 'text'
}

export function viewersSnapshotForTest(): () => void {
  const saved = new Map(viewers)
  return () => {
    viewers.clear()
    for (const [kind, component] of saved) viewers.set(kind, component)
  }
}
