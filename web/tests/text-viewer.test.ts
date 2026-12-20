// The text viewer (PRD-37 C6): line numbers and content as text, reading on piece by piece, only
// the lines near the screen drawn, wrapping, encodings, going to a line, and a piece that fails.
import { beforeEach, describe, expect, it } from 'vitest'
import { resetFileTabs } from '../src/files/fileTabs'
import { resetTextPrefs, TEXT_WRAP_KEY } from '../src/files/textPrefs'
import {
  contentCalls,
  contentKey,
  flush,
  mountTab,
  numbered,
  offsetsAsked,
  piece,
  serve,
  unmountTabsAfterEach,
} from './file-tab-helpers'
import { answer, error, later, useFakeCore } from './harness'

useFakeCore()
unmountTabsAfterEach()

beforeEach(() => {
  resetFileTabs()
  resetTextPrefs()
})

const MiB = 1048576
type Tab = ReturnType<typeof mountTab>

const scrollOf = (w: Tab) => w.get('[data-test=text-scroll]').element as HTMLElement
async function scrollTo(w: Tab, y: number) {
  const el = scrollOf(w)
  el.scrollTop = y
  el.dispatchEvent(new Event('scroll'))
  await flush()
}
const shownLines = (w: Tab) =>
  w.findAll('[data-test=text-line]').map((l) => Number(l.attributes('data-line')))
const codeOf = (w: Tab, n: number) =>
  w.get(`[data-test=text-line][data-line="${n}"] [data-test=text-code]`)

/** A first piece of `MiB` bytes that is only a few lines high. */
const shortPiece = () => 'a\n'.repeat(10) + 'x'.repeat(MiB - 20)

describe('the text viewer', () => {
  it('numbers each line and shows its text as it is (V14)', async () => {
    serve('/w/a.txt', 'one\n<b>two</b>\n')
    const w = mountTab()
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
    const ts = mountTab('/w/a.ts')
    const html = mountTab('/w/b.html')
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
    const w = mountTab()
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
    const w = mountTab()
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
    const w = mountTab()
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
    const w = mountTab()
    await flush()
    const toggle = () => w.get('[data-test=wrap-lines]')
    expect(toggle().text()).toBe('Wrap lines')
    expect(toggle().attributes('aria-pressed')).toBe('false')
    expect(scrollOf(w).classList).toContain('whitespace-pre')
    await toggle().trigger('click')
    expect(toggle().attributes('aria-pressed')).toBe('true')
    expect(scrollOf(w).classList).toContain('whitespace-pre-wrap')
    expect(localStorage.getItem(TEXT_WRAP_KEY)).toBe('true')

    const other = mountTab('/w/b.txt')
    await flush()
    expect(scrollOf(other).classList).toContain('whitespace-pre-wrap')

    // Read again from storage, as on loading the page again.
    resetTextPrefs()
    w.unmount()
    const again = mountTab()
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
    const w = mountTab()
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
    const w = mountTab()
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
    const w = mountTab('/w/a.txt', 'local', 120)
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
    const w = mountTab('/w/a.txt', 'local', 150)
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
      const w = mountTab(path)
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
})
