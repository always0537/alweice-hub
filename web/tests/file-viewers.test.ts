// Which viewer shows a file (PRD-37 I15): the kind picked from its name and its first piece, the
// viewers registered and what stands in for one not registered; and how a file's size reads.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { defineComponent, h } from 'vue'
import {
  registerViewer,
  viewerFor,
  viewerKindOf,
  viewersSnapshotForTest,
} from '../src/files/viewers'
import { texts } from '../src/texts'

describe('viewerKindOf (V1)', () => {
  it('pictures by their name, whatever their bytes', () => {
    for (const name of ['a.png', 'a.JPG', 'a.jpeg', 'a.gif', 'a.webp', 'a.svg', 'a.bmp', 'a.ico']) {
      expect(viewerKindOf(`/w/${name}`, 'text')).toBe('image')
      expect(viewerKindOf(`/w/${name}`, 'binary')).toBe('image')
    }
  })

  it('markdown and html when they are text', () => {
    expect(viewerKindOf('/w/a.md', 'text')).toBe('markdown')
    expect(viewerKindOf('/w/a.markdown', 'text')).toBe('markdown')
    expect(viewerKindOf('/w/a.html', 'text')).toBe('html')
    expect(viewerKindOf('C:\\w\\a.htm', 'text')).toBe('html')
  })

  it('any other text, whatever its name', () => {
    for (const name of ['Makefile', '.env', 'LICENSE', 'app.log.1', 'a.ts', 'a.txt']) {
      expect(viewerKindOf(`/w/${name}`, 'text')).toBe('text')
    }
  })

  it('anything else is other', () => {
    expect(viewerKindOf('/w/a.heic', 'binary')).toBe('other')
    expect(viewerKindOf('/w/a.md', 'binary')).toBe('other')
    expect(viewerKindOf('/w/a.html', 'binary')).toBe('other')
    expect(viewerKindOf('/w/Makefile', 'binary')).toBe('other')
  })
})

describe('registerViewer and viewerFor (V2)', () => {
  const fake = (name: string) => defineComponent({ name, render: () => h('div', name) })
  const Text = fake('FakeText')
  const Other = fake('FakeOther')
  let restore: () => void

  beforeEach(() => {
    restore = viewersSnapshotForTest()
    registerViewer('text', Text)
    registerViewer('other', Other)
  })

  afterEach(() => restore())

  it('gives the viewer registered', () => {
    expect(viewerFor('text')).toBe(Text)
    expect(viewerFor('other')).toBe(Other)
  })

  it('markdown and html show as text, pictures as other, until registered', () => {
    expect(viewerFor('markdown')).toBe(Text)
    expect(viewerFor('html')).toBe(Text)
    expect(viewerFor('image')).toBe(Other)
    const Markdown = fake('FakeMarkdown')
    const Image = fake('FakeImage')
    registerViewer('markdown', Markdown)
    registerViewer('image', Image)
    expect(viewerFor('markdown')).toBe(Markdown)
    expect(viewerFor('image')).toBe(Image)
  })

  it('the one registered last wins', () => {
    const Later = fake('Later')
    registerViewer('text', Later)
    expect(viewerFor('text')).toBe(Later)
    expect(viewerFor('markdown')).toBe(Later)
  })
})

describe('texts.fileSize (V25)', () => {
  it('reads in B, KB, MB and GB', () => {
    expect(texts.fileSize(0)).toBe('0 B')
    expect(texts.fileSize(1023)).toBe('1023 B')
    expect(texts.fileSize(1024)).toBe('1.0 KB')
    expect(texts.fileSize(1536)).toBe('1.5 KB')
    expect(texts.fileSize(1048576)).toBe('1.0 MB')
    expect(texts.fileSize(5 * 1024 ** 3)).toBe('5.0 GB')
  })
})
