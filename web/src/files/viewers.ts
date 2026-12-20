// What shows a file in its tab (PRD-37 I15). The tab (FileTab.vue) reads the file's first piece,
// picks a kind from it and the file's name, and mounts the viewer registered for that kind. Each
// viewer registers itself from a module imported by `registerViewers.ts`, so the tab never imports
// one: a kind whose viewer is not there yet falls back to one that is (`viewerFor`).
import type { Component } from 'vue'
import type { MachineId } from '../api'

export type ViewerKind = 'text' | 'markdown' | 'image' | 'html' | 'other'

/** What every viewer is given; `version` goes up each time the file changed on disk. */
export interface ViewerProps {
  machine: MachineId
  path: string
  line?: number
  version: number
}

/** Shown as pictures whatever their bytes look like (an SVG is text, a PNG is not). */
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

/** Makes `component` the viewer of `kind`; a later one for the same kind replaces it. */
export function registerViewer(kind: ViewerKind, component: Component): void {
  viewers.set(kind, component)
}

/**
 * The viewer of `kind`. Until their own viewers are registered, markdown and html show as text
 * and pictures as files that can only be downloaded.
 */
export function viewerFor(kind: ViewerKind): Component {
  const own = viewers.get(kind)
  if (own) return own
  const fallback: ViewerKind = kind === 'markdown' || kind === 'html' ? 'text' : 'other'
  const found = viewers.get(fallback)
  if (!found) throw new Error(`no viewer registered for ${fallback}`)
  return found
}

/** The last part of `name` after a `.`, in lower case; none for `Makefile` or `.env`. */
function extensionOf(name: string): string | null {
  const dot = name.lastIndexOf('.')
  return dot <= 0 ? null : name.slice(dot + 1).toLowerCase()
}

/** How to show the file `path` whose first piece the core called `chunkKind`. */
export function viewerKindOf(path: string, chunkKind: 'text' | 'binary'): ViewerKind {
  const name = path.split(/[\\/]/).filter((n) => n !== '').at(-1) ?? path
  const ext = extensionOf(name)
  if (ext !== null && IMAGE_EXTENSIONS.includes(ext)) return 'image'
  if (chunkKind === 'binary') return 'other'
  if (ext === 'md' || ext === 'markdown') return 'markdown'
  if (ext === 'html' || ext === 'htm') return 'html'
  return 'text'
}

/** For tests: the registrations as they are now, and how to put them back. */
export function viewersSnapshotForTest(): () => void {
  const saved = new Map(viewers)
  return () => {
    viewers.clear()
    for (const [kind, component] of saved) viewers.set(kind, component)
  }
}
