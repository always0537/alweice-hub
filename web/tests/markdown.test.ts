// Agent answers rendered as Markdown.
import './harness'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { nextTick } from 'vue'
import Markdown from '../src/components/ui/Markdown.vue'

const mounted: VueWrapper[] = []
function render(text: string, streaming = false) {
  const w = mount(Markdown, { props: { text, streaming }, attachTo: document.body })
  mounted.push(w)
  return w
}

function clipboard(write?: (text: string) => Promise<void>) {
  Object.defineProperty(navigator, 'clipboard', {
    value: write && { writeText: vi.fn(write) },
    configurable: true,
  })
  return navigator.clipboard as unknown as { writeText: ReturnType<typeof vi.fn> } | undefined
}

afterEach(() => {
  for (const w of mounted.splice(0)) w.unmount()
  vi.useRealTimers()
  clipboard(undefined)
})

describe('Markdown', () => {
  it('markdown formats and keeps html as text', () => {
    const w = render(
      [
        '**b** and `code`',
        '',
        '- one',
        '- two',
        '',
        '| a | b |',
        '| - | - |',
        '| 1 | 2 |',
        '',
        '<b>x</b>',
        'first line',
        'second line https://example.com/page',
      ].join('\n'),
    )
    const md = w.get('.md')
    expect(md.find('strong').text()).toBe('b')
    expect(md.findAll('ul li').map((li) => li.text())).toEqual(['one', 'two'])
    expect(md.find('table td').text()).toBe('1')
    expect(md.find('p code').text()).toBe('code')
    expect(md.find('b').exists()).toBe(false)
    expect(md.text()).toContain('<b>x</b>')
    expect(md.findAll('br').length).toBeGreaterThan(0)
    expect(md.find('a').attributes('href')).toBe('https://example.com/page')
  })

  it('links are safe and open a new tab', () => {
    const w = render('[a](javascript:alert(1)) and [b](https://e.com)')
    const links = w.findAll('a')
    expect(links).toHaveLength(1)
    expect(links[0]!.attributes('href')).toBe('https://e.com')
    expect(links[0]!.attributes('target')).toBe('_blank')
    expect(links[0]!.attributes('rel')).toBe('noopener noreferrer')
    expect(w.text()).toContain('[a](javascript:alert(1))')
  })

  it('code blocks highlight and copy their text', async () => {
    const w = render(
      [
        '```rust',
        'fn main() { let s = "<b>"; }',
        '```',
        '',
        '```nolang',
        '<b>no</b>',
        '```',
        '',
        '```',
        '<b>plain</b>',
        '```',
        '',
        '```<img src=x onerror=alert(1)>',
        'x',
        '```',
      ].join('\n'),
    )
    const blocks = w.findAll('.code-block')
    expect(blocks).toHaveLength(4)
    expect(blocks[0]!.find('pre').html()).toContain('hljs-')
    expect(blocks[0]!.find('.code-lang').text()).toBe('rust')
    for (const block of blocks.slice(1, 3)) {
      expect(block.find('pre').html()).not.toContain('hljs-')
      expect(block.find('pre b').exists()).toBe(false)
      expect(block.find('pre').text()).toMatch(/<b>(no|plain)<\/b>/)
    }
    // The language name is escaped too.
    expect(blocks[3]!.find('img').exists()).toBe(false)

    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    const board = clipboard(() => Promise.resolve())
    const copy = blocks[0]!.get('button')
    expect(copy.attributes('aria-label')).toBe('Copy code')
    expect(copy.text()).toBe('Copy code')
    await copy.trigger('click')
    await flushPromises()
    expect(board!.writeText).toHaveBeenCalledWith('fn main() { let s = "<b>"; }')
    expect(copy.text()).toBe('Copied')
    vi.advanceTimersByTime(2000)
    expect(copy.text()).toBe('Copy code')

    clipboard(() => Promise.reject(new Error('denied')))
    const other = blocks[1]!.get('button')
    await other.trigger('click')
    await flushPromises()
    expect(other.text()).toBe("Couldn't copy")
    vi.advanceTimersByTime(2000)
    expect(other.text()).toBe('Copy code')
  })

  it('inline code is code while the answer still streams', () => {
    const w = render('看 `foo()` 然後', true)
    expect(w.classes()).toContain('is-streaming')
    expect(w.find('p code').exists()).toBe(true)
    expect(w.find('p code').text()).toBe('foo()')
  })

  it('half a code block heals once it closes', async () => {
    const half = 'a\n```js\nconst x = 1\n\n# not heading'
    const w = render(half, true)
    expect(w.classes()).toContain('is-streaming')
    expect(w.get('pre').text()).toContain('# not heading')
    expect(w.find('h1').exists()).toBe(false)

    await w.setProps({ text: `${half}\n\`\`\`\n\n**done**`, streaming: false })
    await nextTick()
    expect(w.classes()).not.toContain('is-streaming')
    expect(w.get('pre').find('strong').exists()).toBe(false)
    const done = w.get('.md > p:last-child strong')
    expect(done.text()).toBe('done')
  })
})

describe('images in answers', () => {
  it('an image from another site is a link, never an img', () => {
    const w = render('![a](https://e.com/x.png)')
    expect(w.find('img').exists()).toBe(false)
    const a = w.get('a')
    expect(a.attributes('href')).toBe('https://e.com/x.png')
    expect(a.attributes('target')).toBe('_blank')
    expect(a.attributes('rel')).toBe('noopener noreferrer')
    expect(a.text()).toBe('a')
  })

  it('without alt text the link reads its address', () => {
    const w = render('![](https://e.com/x.png)')
    expect(w.find('img').exists()).toBe(false)
    expect(w.get('a').text()).toBe('https://e.com/x.png')
  })

  it('an address without a scheme but another host is a link too', () => {
    const w = render('![a](//e.com/x.png)')
    expect(w.find('img').exists()).toBe(false)
    expect(w.get('a').attributes('href')).toBe('//e.com/x.png')
    expect(w.get('a').text()).toBe('a')
  })

  it('a data image is only its text', () => {
    const w = render('![a](data:image/png;base64,iVBORw0KGgo=)')
    expect(w.find('img').exists()).toBe(false)
    expect(w.find('a').exists()).toBe(false)
    expect(w.get('.md').text()).toBe('a')
  })

  it('an image from another site inside a link is its text, the link kept', () => {
    const w = render('[![CI](https://e.com/b.svg)](https://ci.e.com/run)')
    expect(w.find('img').exists()).toBe(false)
    const links = w.findAll('a')
    expect(links).toHaveLength(1)
    expect(links[0]!.attributes('href')).toBe('https://ci.e.com/run')
    expect(links[0]!.text()).toBe('CI')
  })

  it('a relative image stays an img', () => {
    const w = render('![a](x.png)')
    const img = w.get('img')
    expect(img.attributes('src')).toBe('x.png')
    expect(img.attributes('alt')).toBe('a')
  })
})

describe('the line each block starts at (PRD-65)', () => {
  const TEXT = [
    '# Title', // 1
    '',
    'first',
    'second', // 3-4
    '',
    '- one', // 6
    '- two',
    '  - inner', // 8
    '',
    '| a | b |', // 10
    '| - | - |',
    '| 1 | 2 |', // 12
    '',
    '```js', // 14
    'let x',
    '```',
    '',
    '> quote', // 18
    '',
    '---', // 20
    '',
    '    indented', // 22
  ].join('\n')
  const show = (sourceLines?: boolean) => {
    const w = mount(Markdown, { props: { text: TEXT, sourceLines } })
    mounted.push(w)
    return w
  }

  it('is on it when asked for (V5)', () => {
    const w = show(true)
    const lines = (selector: string) =>
      w.findAll(`.md ${selector}`).map((el) => el.attributes('data-source-line'))
    expect(lines('h1')).toEqual(['1'])
    expect(lines('> p')).toEqual(['3'])
    expect(lines('li')).toEqual(['6', '7', '8'])
    expect(lines('table')).toEqual(['10'])
    expect(lines('tbody tr')).toEqual(['12'])
    expect(lines('.code-block')).toEqual(['14'])
    expect(lines('blockquote')).toEqual(['18'])
    expect(lines('hr')).toEqual(['20'])
    expect(lines('> pre')).toEqual(['22'])
  })

  it('is not there otherwise, also after a text that had it (V5)', () => {
    const before = show().get('.md').element.innerHTML
    expect(before).not.toContain('data-source-line')
    expect(before).toContain('<div class="code-block"><div class="code-head">')
    const marked = show(true).get('.md').element.innerHTML
    expect(show(false).get('.md').element.innerHTML).toBe(before)
    expect(marked.replace(/ data-source-line="\d+"/g, '')).toBe(before)
  })
})
