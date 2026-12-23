// The text viewer (PRD-37 C6): line numbers and content as text, reading on piece by piece, only
// the lines near the screen drawn, wrapping, encodings, going to a line, and a piece that fails.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { fileTabEntry, resetFileTabs } from '../src/files/fileTabs'
import { lineAt } from '../src/files/textDoc'
import { resetTextPrefs, setWrap, TEXT_WRAP_KEY, useWrap } from '../src/files/textPrefs'
import {
  bytesOf,
  contentCalls,
  contentKey,
  filesChanged,
  flush,
  mountTextViewer,
  numbered,
  offsetsAsked,
  openEvents,
  piece,
  serve,
  statOf,
  unmountTabsAfterEach,
} from './file-tab-helpers'
import { answer, error, later, useFakeCore } from './harness'
import { fakeResizes } from './resize-helpers'

useFakeCore()
unmountTabsAfterEach()

beforeEach(() => {
  resetFileTabs()
  resetTextPrefs()
})

afterEach(() => vi.restoreAllMocks())

const MiB = 1048576
type Tab = ReturnType<typeof mountTextViewer>

const scrollOf = (w: Tab) => w.get('[data-test=text-scroll]').element as HTMLElement
async function scrollTo(w: Tab, y: number) {
  const el = scrollOf(w)
  el.scrollTop = y
  el.dispatchEvent(new Event('scroll'))
  await flush()
}
const shownLines = (w: Tab) =>
  w.findAll('[data-test=text-line]').map((l) => Number(l.attributes('data-line')))
/** Line `i` (from 0) of what the tab of /w/a.txt has read. */
const shownText = (i: number) => lineAt(fileTabEntry('local', '/w/a.txt').text!, i)
const codeOf = (w: Tab, n: number) =>
  w.get(`[data-test=text-line][data-line="${n}"] [data-test=text-code]`)

/** A first piece of `MiB` bytes that is only a few lines high. */
const shortPiece = () => 'a\n'.repeat(10) + 'x'.repeat(MiB - 20)

describe('the text viewer', () => {
  it('numbers each line and shows its text as it is (V14)', async () => {
    serve('/w/a.txt', 'one\n<b>two</b>\n')
    const w = mountTextViewer()
    await flush()
    const lines = w.findAll('[data-test=text-line]')
    expect(lines).toHaveLength(2)
    expect(lines.map((l) => l.get('[data-test=line-number]').text())).toEqual(['1', '2'])
    expect(lines.map((l) => l.get('[data-test=text-code]').text())).toEqual(['one', '<b>two</b>'])
    expect(w.find('[data-test=text-code] b').exists()).toBe(false)
  })

  it('code is not highlighted: only its text (V17)', async () => {
    serve('/w/a.ts', 'const x = 1\n')
    serve('/w/b.html', '<b>x</b>')
    const ts = mountTextViewer('/w/a.ts')
    const html = mountTextViewer('/w/b.html')
    await flush()
    const code = codeOf(ts, 1)
    expect(code.text()).toBe('const x = 1')
    expect(code.element.children).toHaveLength(0)
    const tag = codeOf(html, 1)
    expect(tag.text()).toBe('<b>x</b>')
    expect(tag.element.children).toHaveLength(0)
  })

  it('shows the first piece while the next is on its way, reading on while short (V15)', async () => {
    const second = later()
    answer(contentKey('/w/a.txt'), piece(shortPiece(), { size: 3_000_000 }))
    answer(contentKey('/w/a.txt', MiB), second.reply)
    answer('POST /api/files/watch', { status: 200, body: { lease: 'L1', watching: [], fallback: [] } })
    answer('POST /api/files/stat', {
      status: 200,
      body: { items: [{ path: '/w/a.txt', kind: 'file', size: 3_000_000, mtime: 1 }] },
    })
    const w = mountTextViewer()
    await flush()
    expect(codeOf(w, 1).text()).toBe('a')
    expect(contentCalls('/w/a.txt', MiB)).toHaveLength(1)
    await scrollTo(w, 0)
    // One at a time.
    expect(contentCalls('/w/a.txt', MiB)).toHaveLength(1)
    expect(offsetsAsked('/w/a.txt')).toEqual([0, MiB])
    answer(contentKey('/w/a.txt', 2 * MiB), later().reply)
    second.give(piece('y\n'.repeat(MiB / 2), { size: 3_000_000, later: true }))
    await flush()
    expect(codeOf(w, 11).text()).toBe('x'.repeat(MiB - 20) + 'y')
  })

  it('a long first piece: reads on only near its end (V15)', async () => {
    const line = 'abcdefg\n'
    const lines = MiB / line.length
    answer(contentKey('/w/a.txt'), piece(line.repeat(lines), { size: 3_000_000 }))
    answer(contentKey('/w/a.txt', MiB), later().reply)
    answer('POST /api/files/watch', { status: 200, body: { lease: 'L1', watching: [], fallback: [] } })
    answer('POST /api/files/stat', {
      status: 200,
      body: { items: [{ path: '/w/a.txt', kind: 'file', size: 3_000_000, mtime: 1 }] },
    })
    const w = mountTextViewer()
    await flush()
    expect(offsetsAsked('/w/a.txt')).toEqual([0])
    const bottom = lines * 20
    const screen = window.innerHeight
    await scrollTo(w, bottom - 4 * screen)
    expect(offsetsAsked('/w/a.txt')).toEqual([0])
    await scrollTo(w, bottom - 3 * screen + 10)
    expect(offsetsAsked('/w/a.txt')).toEqual([0, MiB])
    await scrollTo(w, bottom - screen)
    expect(offsetsAsked('/w/a.txt')).toEqual([0, MiB])
  })

  it('draws only the lines near the screen (V16)', async () => {
    serve('/w/a.txt', numbered(10000))
    const w = mountTextViewer()
    await flush()
    expect(shownLines(w).length).toBeLessThan(300)
    expect(shownLines(w)).toContain(1)
    await scrollTo(w, 100000)
    const shown = shownLines(w)
    expect(shown.length).toBeLessThan(300)
    expect(shown).toContain(5000)
    expect(shown).not.toContain(1)
    expect(codeOf(w, 5000).text()).toBe('line 5000')
  })

  it('wraps lines when asked, for every text tab, and remembers it (V18)', async () => {
    serve('/w/a.txt', 'one\n')
    serve('/w/b.txt', 'two\n')
    const w = mountTextViewer()
    await flush()
    const toggle = () => w.get('[data-test=wrap-lines]')
    expect(toggle().text()).toBe('Wrap lines')
    expect(toggle().attributes('aria-pressed')).toBe('false')
    expect(scrollOf(w).classList).toContain('whitespace-pre')
    await toggle().trigger('click')
    expect(toggle().attributes('aria-pressed')).toBe('true')
    expect(scrollOf(w).classList).toContain('whitespace-pre-wrap')
    expect(localStorage.getItem(TEXT_WRAP_KEY)).toBe('true')

    const other = mountTextViewer('/w/b.txt')
    await flush()
    expect(scrollOf(other).classList).toContain('whitespace-pre-wrap')

    // Read again from storage, as on loading the page again.
    resetTextPrefs()
    w.unmount()
    const again = mountTextViewer()
    await flush()
    expect(again.get('[data-test=wrap-lines]').attributes('aria-pressed')).toBe('true')
  })

  it('shows the encoding found and reads again in another one (V19)', async () => {
    answer(
      contentKey('/w/a.txt'),
      piece([0xa4, 0xa4, 0xa4, 0xe5, 0x0a], { encoding: 'big5' }),
      piece([0xd6, 0xd0, 0xce, 0xc4, 0x0a], { encoding: 'big5' }),
    )
    answer('POST /api/files/watch', { status: 200, body: { lease: 'L1', watching: [], fallback: [] } })
    answer('POST /api/files/stat', {
      status: 200,
      body: { items: [{ path: '/w/a.txt', kind: 'file', size: 5, mtime: 1 }] },
    })
    const w = mountTextViewer()
    await flush()
    expect(codeOf(w, 1).text()).toBe('中文')
    const button = w.get('[data-test=encoding]')
    expect(button.text()).toBe('Big5')
    expect(button.attributes('aria-label')).toBe('Reopen with encoding')
    await scrollTo(w, 0)
    await button.trigger('click')
    const menu = w.get('[data-test=encoding-menu]')
    expect(menu.text()).toContain('Reopen with encoding')
    const options = menu.findAll('[data-test=encoding-option]')
    expect(options.map((o) => o.text())).toEqual([
      'UTF-8',
      'UTF-16 LE',
      'UTF-16 BE',
      'Big5',
      'GBK',
      'GB18030',
      'Shift JIS',
      'EUC-JP',
      'EUC-KR',
      'Windows-1252',
    ])
    expect(options.filter((o) => o.attributes('aria-checked') === 'true').map((o) => o.text())).toEqual([
      'Big5',
    ])
    expect(options[0]!.attributes('role')).toBe('menuitemradio')
    await options.find((o) => o.text() === 'GBK')!.trigger('click')
    await flush()
    expect(contentCalls('/w/a.txt')).toHaveLength(2)
    expect(w.get('[data-test=encoding]').text()).toBe('GBK')
    expect(codeOf(w, 1).text()).toBe('中文')
    expect(scrollOf(w).scrollTop).toBe(0)
  })

  it("an encoding not on the list shows in capitals, first on it (V19)", async () => {
    serve('/w/a.txt', 'abc\n', { encoding: 'windows-1251' })
    const w = mountTextViewer()
    await flush()
    expect(w.get('[data-test=encoding]').text()).toBe('WINDOWS-1251')
    await w.get('[data-test=encoding]').trigger('click')
    const options = w.findAll('[data-test=encoding-option]')
    expect(options[0]!.text()).toBe('WINDOWS-1251')
    expect(options[0]!.attributes('aria-checked')).toBe('true')
    expect(options).toHaveLength(11)
  })

  it('goes to the line asked for, marked (V20)', async () => {
    serve('/w/a.txt', numbered(300))
    const w = mountTextViewer('/w/a.txt', 'local', 120)
    await flush()
    const marked = () => w.get('[data-test=line-target]').element.closest('[data-test=text-line]')
    expect(marked()?.getAttribute('data-line')).toBe('120')
    expect(scrollOf(w).scrollTop).toBe((120 - 4) * 20)
    await w.setProps({ line: 30 })
    await flush()
    expect(marked()?.getAttribute('data-line')).toBe('30')
    expect(scrollOf(w).scrollTop).toBe(520)
    await w.setProps({ line: 500 })
    await flush()
    expect(w.find('[data-test=line-target]').exists()).toBe(false)
    expect(scrollOf(w).scrollTop).toBe(300 * 20 - window.innerHeight)
  })

  it('reads on until the line asked for is read (V20)', async () => {
    const first = numbered(100)
    const rest = numbered(100, 101)
    const size = first.length + rest.length
    answer(contentKey('/w/a.txt'), piece(first, { size }))
    answer(contentKey('/w/a.txt', first.length), piece(rest, { size, later: true }))
    answer('POST /api/files/watch', { status: 200, body: { lease: 'L1', watching: [], fallback: [] } })
    answer('POST /api/files/stat', {
      status: 200,
      body: { items: [{ path: '/w/a.txt', kind: 'file', size, mtime: 1 }] },
    })
    const w = mountTextViewer('/w/a.txt', 'local', 150)
    await flush()
    expect(offsetsAsked('/w/a.txt')).toEqual([0, first.length])
    expect(w.get('[data-test=line-target]').element.closest('[data-test=text-line]')?.getAttribute('data-line')).toBe(
      '150',
    )
    expect(scrollOf(w).scrollTop).toBe((150 - 4) * 20)
  })

  it('keeps what was read when a piece fails, and tries it again from there (V21)', async () => {
    const cut = () =>
      new ReadableStream<Uint8Array>({
        start(c) {
          c.enqueue(new Uint8Array([0x61]))
          c.error(new Error('cut'))
        },
      })
    for (const failure of [
      error(400, 'BAD_REQUEST', 'x'),
      { status: 200, headers: { 'X-File-Size': String(2 * MiB), 'X-File-Mtime': '1' }, raw: cut() },
    ]) {
      resetFileTabs()
      const path = failure.status === 400 ? '/w/a.txt' : '/w/b.txt'
      answer(contentKey(path), piece(shortPiece(), { size: 2 * MiB }))
      answer(contentKey(path, MiB), failure, piece('z\n'.repeat(MiB / 2), { size: 2 * MiB, later: true }))
      answer('POST /api/files/watch', { status: 200, body: { lease: 'L1', watching: [], fallback: [] } })
      answer('POST /api/files/stat', {
        status: 200,
        body: { items: [{ path, kind: 'file', size: 2 * MiB, mtime: 1 }] },
      })
      const w = mountTextViewer(path)
      await flush()
      const failed = w.get('[data-test=chunk-error]')
      expect(failed.text()).toContain('Cannot read this file.')
      expect(codeOf(w, 1).text()).toBe('a')
      await failed.get('button').trigger('click')
      await flush()
      expect(offsetsAsked(path)).toEqual([0, MiB, MiB])
      expect(w.find('[data-test=chunk-error]').exists()).toBe(false)
      expect(codeOf(w, 12).text()).toBe('z')
    }
  })

  describe('a file that changed', () => {
    let mtime = 1
    /** The file on disk now holds `text`: its stat says so, and a `files.changed` comes. */
    async function changedTo(text: string, pieces: [number, string][] = [[0, text]]) {
      mtime++
      const all = bytesOf(text)
      for (const [offset] of pieces) {
        answer(
          contentKey('/w/a.txt', offset),
          piece(all.subarray(offset, offset + MiB), { size: all.length, mtime, later: offset > 0 }),
        )
      }
      answer('POST /api/files/stat', statOf('/w/a.txt', all.length, mtime))
      filesChanged('/w/a.txt')
      await flush()
    }

    beforeEach(() => {
      mtime = 1
    })

    it('a log that only grew: only what is new is read and added, nothing moves (V22)', async () => {
      openEvents()
      const text = ('x'.repeat(99) + '\n').repeat(1024)
      serve('/w/a.txt', text)
      const w = mountTextViewer()
      await flush()
      await scrollTo(w, 1000)
      const tailStart = 1024 * 100 - 65536
      const grown = text + 'a new line\n'
      await changedTo(grown, [[tailStart, grown]])
      expect(offsetsAsked('/w/a.txt')).toEqual([0, tailStart])
      expect(scrollOf(w).scrollTop).toBe(1000)
      await scrollTo(w, 1025 * 20 - window.innerHeight)
      expect(codeOf(w, 1025).text()).toBe('a new line')
      expect(contentCalls('/w/a.txt')).toHaveLength(1)
    })

    it('read again: the screen stays, or its top line, or the end shows (V23)', async () => {
      openEvents()
      const lines = numbered(300).split('\n').slice(0, 300)
      const textOf = (ls: string[]) => ls.map((l) => `${l}\n`).join('')
      serve('/w/a.txt', textOf(lines))
      const w = mountTextViewer()
      await flush()
      await scrollTo(w, 1980)
      expect(codeOf(w, 100).text()).toBe('line 100')

      // (a) A change below the screen, the size the same.
      const a = [...lines]
      a[249] = 'LINE 250'
      await changedTo(textOf(a))
      expect(contentCalls('/w/a.txt').length).toBeGreaterThan(1)
      expect(shownText(249)).toBe('LINE 250')
      expect(scrollOf(w).scrollTop).toBe(1980)

      // (b) Five lines before line 10: line 100 stays at the top.
      const b = [...a.slice(0, 9), 'n1', 'n2', 'n3', 'n4', 'n5', ...a.slice(9)]
      await changedTo(textOf(b))
      expect(scrollOf(w).scrollTop).toBe(1980)
      expect(codeOf(w, 100).text()).toBe('line 95')

      // (c) Shorter than where it is scrolled to: the end.
      await changedTo(textOf(lines.slice(0, 50)))
      expect(scrollOf(w).scrollTop).toBe(Math.max(0, 50 * 20 - window.innerHeight))
      expect(w.findAll('[data-test=text-line]')).toHaveLength(50)
    })

    it('grown but not at its end: read again from the start (V23)', async () => {
      openEvents()
      const text = ('x'.repeat(99) + '\n').repeat(1024)
      serve('/w/a.txt', text)
      const w = mountTextViewer()
      await flush()
      const tailStart = 1024 * 100 - 65536
      const other = text.slice(0, -100) + 'y'.repeat(99) + '\n' + 'more\n'
      await changedTo(other, [
        [tailStart, other],
        [0, other],
      ])
      expect(offsetsAsked('/w/a.txt')).toEqual([0, tailStart, 0])
      expect(shownText(1023)).toBe('y'.repeat(99))
      expect(shownText(1024)).toBe('more')
      expect(w.find('[data-test=chunk-error]').exists()).toBe(false)
    })
  })

  it('markdown shown as text is read in the encoding the core found', async () => {
    serve('/w/a.md', [0xff, 0xfe, 0x23, 0x00, 0x20, 0x00, 0x2d, 0x4e, 0x0a, 0x00], {
      encoding: 'utf-16le',
    })
    const w = mountTextViewer('/w/a.md')
    await flush()
    expect(w.get('[data-test=encoding]').text()).toBe('UTF-16 LE')
    expect(codeOf(w, 1).text()).toBe('# 中')
  })
})

describe('its width changing (PRD-42 V21)', () => {
  /** 300 lines, each as many rows as `rows` says once they wrap. */
  async function shown() {
    const { resized, frame } = fakeResizes()
    const size = { width: 800, rows: 1, scrollbar: 0 }
    const prefs = useWrap()
    const lineHeight = () => (prefs.wrap ? size.rows * 20 : 20)
    vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(
      () => size.width - size.scrollbar,
    )
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockImplementation(() => size.width)
    vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.dataset.block === undefined ? 0 : this.children.length * lineHeight()
    })
    vi.spyOn(HTMLElement.prototype, 'offsetTop', 'get').mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.dataset.line === undefined ? 0 : ((Number(this.dataset.line) - 1) % 50) * lineHeight()
    })
    serve('/w/a.txt', numbered(300))
    const w = mountTextViewer()
    await flush()
    /** Until every block drawn has told its height. */
    const settle = async () => {
      for (let i = 0; i < 5; i++) {
        resized()
        await flush()
      }
    }
    await settle()
    const scroll = async (y: number) => {
      await scrollTo(w, y)
      frame()
    }
    /** Where line `n` starts, from the top of what shows. */
    const topOf = (n: number) => {
      const line = w.get<HTMLElement>(`[data-test=text-line][data-line="${n}"]`).element
      const block = line.closest<HTMLElement>('[data-block]')!
      return parseFloat(block.style.top) + line.offsetTop - scrollOf(w).scrollTop
    }
    return { w, size, settle, scroll, topOf, top: () => scrollOf(w).scrollTop }
  }

  it('keeps the line at the top where it was, once lines wrap', async () => {
    setWrap(true)
    const { w, size, settle, scroll, topOf, top } = await shown()
    await scroll(119 * 20 + 5)
    expect(topOf(120)).toBe(-5)
    for (const [width, rows] of [[400, 2], [200, 4], [800, 1]] as const) {
      Object.assign(size, { width, rows })
      // As the browser may, before the change of width is told.
      await scroll(top() + 60)
      await settle()
      expect(topOf(120)).toBe(-5)
      await scroll(top())
    }
    // Only a scrollbar came: where it is scrolled to by then stays.
    size.scrollbar = 7
    const y = top() + 60
    await scrollTo(w, y)
    await settle()
    expect(top()).toBe(y)
    // The reader goes on from there.
    await scroll(1000)
    await settle()
    expect(top()).toBe(1000)
  })

  it('scrolls nothing where they do not', async () => {
    const { size, settle, scroll, top } = await shown()
    await scroll(1003)
    Object.assign(size, { width: 400, rows: 2 })
    await settle()
    expect(top()).toBe(1003)
  })
})
