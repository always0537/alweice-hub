// A picture file in its tab: always an <img> at the raw file's address, a new address when the file
// changes, zooming in steps, and a picture that cannot be read; and the viewer registered for them.
import { afterEach, describe, expect, it } from 'vitest'
import { mount, type VueWrapper } from '@vue/test-utils'
import ImageViewer from '../src/components/files/ImageViewer.vue'
import { rawUrl } from '../src/files/api'
import { viewerFor } from '../src/files/viewers'
import '../src/files/registerViewers'
import { machinesState } from '../src/machines'
import { box } from './file-tab-helpers'
import { useFakeCore } from './harness'

useFakeCore()

const mounted: VueWrapper[] = []

function mountViewer(path = '/w/a.png', machine = 'local', version = 0) {
  const w = mount(ImageViewer, { props: { machine, path, version }, attachTo: document.body })
  mounted.push(w)
  return w
}

const img = (w: VueWrapper) => w.get('[data-test=image]')

/** The picture loads, `width` px wide of its own. */
async function loaded(w: VueWrapper, width: number) {
  Object.defineProperty(img(w).element, 'naturalWidth', { value: width, configurable: true })
  await img(w).trigger('load')
}

afterEach(() => {
  for (const w of mounted.splice(0)) w.unmount()
  machinesState.list = []
})

describe('the picture (V18)', () => {
  it('is an img at the raw file, its address new for each version', async () => {
    const w = mountViewer()
    expect(img(w).attributes('src')).toBe(`${rawUrl('local', '/w/a.png')}&v=0`)
    expect(img(w).attributes('alt')).toBe('a.png')
    await w.setProps({ version: 1 })
    expect(img(w).attributes('src')).toBe(`${rawUrl('local', '/w/a.png')}&v=1`)
  })

  it('shows an SVG as an img too', () => {
    const w = mountViewer('/w/a.svg')
    expect(img(w).element.tagName).toBe('IMG')
    expect(img(w).attributes('src')).toBe(`${rawUrl('local', '/w/a.svg')}&v=0`)
    for (const tag of ['object', 'iframe', 'embed', 'svg']) {
      expect(w.get('[data-test=image-scroll]').find(tag).exists(), tag).toBe(false)
    }
  })

  it('reads a picture of another machine through it', () => {
    machinesState.list = [box()]
    const w = mountViewer('/w/a.png', 'm1')
    expect(img(w).attributes('src')).toMatch(/^\/api\/machines\/m1\/api\/files\/raw\?/)
  })
})

describe('zooming (V19)', () => {
  const zoomIn = (w: VueWrapper) => w.get('[data-test=zoom-in]')
  const zoomOut = (w: VueWrapper) => w.get('[data-test=zoom-out]')
  const style = (w: VueWrapper) => (img(w).element as HTMLImageElement).style

  it('starts fitted to the view, without a size set', () => {
    const w = mountViewer()
    expect(img(w).attributes('data-zoom')).toBe('fit')
    expect(style(w).maxWidth).toBe('100%')
    expect(style(w).maxHeight).toBe('100%')
    expect(style(w).width).toBe('')
    expect(w.get('[data-test=zoom-level]').text()).toBe('Fit')
  })

  it('goes up and down in steps from the fitted scale, keeping its shape', async () => {
    const w = mountViewer()
    await loaded(w, 400)
    await zoomIn(w).trigger('click')
    expect(style(w).width).toBe('600px')
    expect(style(w).height).toBe('auto')
    expect(w.get('[data-test=zoom-level]').text()).toBe('150%')
    await zoomOut(w).trigger('click')
    await zoomOut(w).trigger('click')
    expect(style(w).width).toBe('300px')
    expect(w.get('[data-test=zoom-level]').text()).toBe('75%')
    await w.get('[data-test=zoom-fit]').trigger('click')
    expect(img(w).attributes('data-zoom')).toBe('fit')
    expect(style(w).maxWidth).toBe('100%')
  })

  it('stops at the largest and the smallest step', async () => {
    const w = mountViewer()
    await loaded(w, 400)
    for (let i = 0; i < 6; i++) await zoomIn(w).trigger('click')
    expect(img(w).attributes('data-zoom')).toBe('8')
    expect(zoomIn(w).attributes('disabled')).toBeDefined()
    expect(zoomOut(w).attributes('disabled')).toBeUndefined()
    for (let i = 0; i < 10; i++) await zoomOut(w).trigger('click')
    expect(img(w).attributes('data-zoom')).toBe('0.1')
    expect(zoomOut(w).attributes('disabled')).toBeDefined()
    expect(zoomIn(w).attributes('disabled')).toBeUndefined()
  })

  it('cannot zoom a picture without a size of its own', async () => {
    const w = mountViewer('/w/a.svg')
    await loaded(w, 0)
    expect(zoomIn(w).attributes('disabled')).toBeDefined()
    expect(zoomOut(w).attributes('disabled')).toBeDefined()
  })
})

describe('a picture that cannot be read (V20)', () => {
  it('says so, and Retry loads it from a new address', async () => {
    const w = mountViewer()
    await img(w).trigger('error')
    expect(w.get('[data-test=viewer-error]').text()).toBe('Cannot read this file.')
    expect(w.find('[data-test=image]').exists()).toBe(false)
    await w.get('[data-test=viewer-retry]').trigger('click')
    expect(w.find('[data-test=viewer-error]').exists()).toBe(false)
    expect(img(w).attributes('src')).toBe(`${rawUrl('local', '/w/a.png')}&v=0&r=1`)
  })

  it('keeps the picture shown when a new version cannot be read', async () => {
    const w = mountViewer()
    await loaded(w, 400)
    await w.setProps({ version: 1 })
    await img(w).trigger('error')
    expect(w.find('[data-test=viewer-error]').exists()).toBe(false)
    expect(img(w).attributes('src')).toBe(`${rawUrl('local', '/w/a.png')}&v=0`)
  })
})

describe('registered (V17)', () => {
  it('is the viewer of pictures', () => {
    expect(viewerFor('image')).toBe(ImageViewer)
  })
})
