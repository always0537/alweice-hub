// Markdown files laid out the way GitHub shows them: what is drawn, what the allow list takes out,
// heading ids, the addresses of pictures and links, source lines and table alignment; and the
// rules that keep the view in place when the file changes.
import './harness'
import { afterEach, describe, expect, it } from 'vitest'
import { rawUrl } from '../src/files/api'
import {
  classifyLink,
  renderMarkdownFile,
  scrollAfterChange,
  slugify,
  topAnchor,
  visibleEndLine,
  type BlockBox,
  type MdContext,
} from '../src/files/markdownFile'
import { joinPath } from '../src/files/path'
import { machinesState } from '../src/machines'
import { box } from './file-tab-helpers'

const ctx: MdContext = { machine: 'local', dir: '/w/docs' }

/** The rendered file, in an element of class `md` so selectors read as in the page. */
function render(text: string, context: MdContext = ctx): HTMLDivElement {
  const div = document.createElement('div')
  div.className = 'md'
  div.innerHTML = renderMarkdownFile(text, context)
  return div
}

afterEach(() => {
  machinesState.list = []
})

describe('layout (V3)', () => {
  it('draws what GitHub draws', () => {
    const el = render(
      [
        '# A',
        '',
        '- one',
        '- two',
        '',
        '| a | b |',
        '| - | - |',
        '| 1 | 2 |',
        '',
        '**b** ~~s~~ https://e.com/page',
      ].join('\n'),
    )
    expect(el.querySelector('h1')!.textContent).toBe('A')
    expect([...el.querySelectorAll('ul li')].map((li) => li.textContent)).toEqual(['one', 'two'])
    expect(el.querySelector('table td')!.textContent).toBe('1')
    expect(el.querySelector('strong')!.textContent).toBe('b')
    expect(el.querySelector('s')!.textContent).toBe('s')
    expect(el.querySelector('a')!.getAttribute('href')).toBe('https://e.com/page')
  })

  it('highlights code blocks as answers do, in a pre of the file itself', () => {
    const el = render(['```ts', 'const x = 1', '```', '', '```nolang', '<b>no</b>', '```'].join('\n'))
    const blocks = el.querySelectorAll(':scope > pre')
    expect(blocks).toHaveLength(2)
    expect(blocks[0]!.querySelector('code.hljs span.hljs-keyword')!.textContent).toBe('const')
    expect(blocks[1]!.querySelector('code.hljs')!.textContent).toBe('<b>no</b>\n')
    expect(blocks[1]!.querySelector('b')).toBeNull()
  })

  it('joins lines with a single newline between them', () => {
    const el = render('first\nsecond')
    expect(el.querySelector('br')).toBeNull()
    expect(el.querySelector('p')!.textContent).toBe('first\nsecond')
  })

  it('keeps HTML used for layout', () => {
    const el = render(
      '<details><summary>s</summary>b</details>\n\na<br>b <img src="x.png" width="20"> <kbd>K</kbd> <sup>2</sup>',
    )
    expect(el.querySelector('details summary')!.textContent).toBe('s')
    expect(el.querySelector('br')).not.toBeNull()
    expect(el.querySelector('img')!.getAttribute('width')).toBe('20')
    expect(el.querySelector('kbd')!.textContent).toBe('K')
    expect(el.querySelector('sup')!.textContent).toBe('2')
  })
})

describe('sanitizing (V4)', () => {
  it('takes out elements not on the list', () => {
    const el = render(
      [
        '<script>x()</script>',
        '<style>p{}</style>',
        '<link rel="stylesheet" href="a.css">',
        '<base href="https://e.com/">',
        '<meta http-equiv="refresh" content="0">',
        '<form><input value="a"><button>b</button></form>',
        '<iframe src="https://e.com"></iframe>',
        '<object data="a.swf"></object>',
        '<svg><circle r="1"/></svg>',
      ].join('\n'),
    )
    for (const tag of ['script', 'style', 'link', 'base', 'meta', 'form', 'input', 'iframe', 'object', 'svg', 'button']) {
      expect(el.querySelector(tag), tag).toBeNull()
    }
  })

  it('takes out style, event and data attributes', () => {
    const el = render('<p style="color:red" onclick="x()" data-x="1">a</p><img src="x.png" onerror="x()">')
    const p = el.querySelector('p')!
    expect(p.hasAttribute('style')).toBe(false)
    expect(p.hasAttribute('onclick')).toBe(false)
    expect(p.hasAttribute('data-x')).toBe(false)
    expect(el.querySelector('img')!.hasAttribute('onerror')).toBe(false)
  })

  it('keeps links only to the web, mail, the file system and the page', () => {
    const el = render(
      '<a href="javascript:alert(1)">j</a><a href="ftp://x">j</a><a href="file:///etc/passwd">j</a>',
    )
    const links = el.querySelectorAll('a')
    expect(links).toHaveLength(3)
    for (const a of links) {
      expect(a.hasAttribute('href')).toBe(false)
      expect(a.textContent).toBe('j')
    }
  })

  it('keeps pictures only from the web, data images and the file system', () => {
    const el = render('<img src="data:text/html,x"><img src="javascript:x">')
    for (const img of el.querySelectorAll('img')) expect(img.hasAttribute('src')).toBe(false)
  })

  it('keeps only the classes markdown-it and highlight.js make', () => {
    const el = render('<span class="hljs-keyword fixed inset-0">a</span><span class="fixed">b</span>')
    const spans = el.querySelectorAll('span')
    expect(spans[0]!.getAttribute('class')).toBe('hljs-keyword')
    expect(spans[1]!.hasAttribute('class')).toBe(false)
  })
})

describe('ids (V5)', () => {
  it('makes heading ids as GitHub does, with the prefix', () => {
    expect(slugify('安裝 Guide!')).toBe('安裝-guide')
    expect(slugify('A  b')).toBe('a--b')
    const el = render('# 安裝 Guide!\n\n## Setup\n\n## Setup')
    expect(el.querySelector('h1')!.getAttribute('id')).toBe('user-content-安裝-guide')
    expect([...el.querySelectorAll('h2')].map((h) => h.getAttribute('id'))).toEqual([
      'user-content-setup',
      'user-content-setup-1',
    ])
  })

  it('prefixes ids and names written in HTML once', () => {
    const el = render('<p id="x" name="y">a</p><p id="user-content-z">b</p>')
    const [p1, p2] = el.querySelectorAll('p')
    expect(p1!.getAttribute('id')).toBe('user-content-x')
    expect(p1!.getAttribute('name')).toBe('user-content-y')
    expect(p2!.getAttribute('id')).toBe('user-content-z')
  })
})

describe('addresses (V6)', () => {
  it('reads relative pictures from the file folder on its machine', () => {
    const el = render('![x](圖片.png)\n\n<img src="../img/a%20b.png?v=1#t">')
    const imgs = el.querySelectorAll('img')
    expect(imgs[0]!.getAttribute('src')).toBe(rawUrl('local', '/w/docs/圖片.png'))
    expect(imgs[1]!.getAttribute('src')).toBe(rawUrl('local', '/w/img/a b.png'))
  })

  it('leaves web and data pictures as they are', () => {
    const data = 'data:image/png;base64,iVBORw0KGgo='
    const el = render(`![a](https://e.com/x.png) ![b](${data})`)
    const imgs = el.querySelectorAll('img')
    expect(imgs[0]!.getAttribute('src')).toBe('https://e.com/x.png')
    expect(imgs[1]!.getAttribute('src')).toBe(data)
  })

  it('works out pictures on another machine with its separators', () => {
    machinesState.list = [box({ os: 'windows' })]
    const el = render('![x](x.png)', { machine: 'm1', dir: 'C:\\w' })
    expect(el.querySelector('img')!.getAttribute('src')).toBe(rawUrl('m1', 'C:\\w\\x.png'))
  })

  it('never reads a picture from a network path written in the file', () => {
    machinesState.list = [box({ os: 'windows' })]
    const el = render(
      '![a](\\\\\\\\evil\\\\s\\\\x.png) <img src="\\\\evil\\s\\x.png"> ![c](/\\evil/s/x.png) ![d](%2F%2Fevil/s/x.png)',
      { machine: 'm1', dir: 'C:\\w' },
    )
    const imgs = el.querySelectorAll('img')
    expect(imgs).toHaveLength(4)
    for (const img of imgs) expect(img.hasAttribute('src')).toBe(false)
  })

  it('tells what each link does', () => {
    expect(classifyLink('https://e.com', ctx)).toEqual({ kind: 'external' })
    expect(classifyLink('mailto:a@b', ctx)).toEqual({ kind: 'external' })
    const anchor = render('[安裝](#安裝)').querySelector('a')!.getAttribute('href')!
    expect(anchor).toBe('#%E5%AE%89%E8%A3%9D')
    expect(classifyLink(anchor, ctx)).toEqual({ kind: 'anchor', id: 'user-content-安裝' })
    expect(classifyLink('#user-content-x', ctx)).toEqual({ kind: 'anchor', id: 'user-content-x' })
    expect(classifyLink('./b.md#s', ctx)).toEqual({ kind: 'file', path: '/w/docs/b.md' })
    expect(classifyLink('../c.md?x', ctx)).toEqual({ kind: 'file', path: '/w/c.md' })
    expect(classifyLink('docs/', ctx)).toEqual({
      kind: 'file',
      path: joinPath('local', '/w/docs', 'docs/'),
    })
    expect(classifyLink('', ctx)).toEqual({ kind: 'none' })
    expect(classifyLink('ftp://x', ctx)).toEqual({ kind: 'none' })
    expect(classifyLink('%5C%5Cevil%5Cs', ctx)).toEqual({ kind: 'none' })
    expect(classifyLink('/\\evil/s', ctx)).toEqual({ kind: 'none' })
  })

  it('opens only links to the web in a new tab', () => {
    const el = render('[a](https://e.com) [b](./b.md) [c](#c)')
    const [web, file, anchor] = el.querySelectorAll('a')
    expect(web!.getAttribute('target')).toBe('_blank')
    expect(web!.getAttribute('rel')).toBe('noopener noreferrer')
    for (const a of [file!, anchor!]) {
      expect(a.hasAttribute('target')).toBe(false)
      expect(a.hasAttribute('rel')).toBe(false)
    }
  })
})

describe('source lines and tables (V7)', () => {
  it('marks each block with the line it starts at', () => {
    const el = render(
      ['# T', '', 'para', '', '- item', '', '| a |', '| - |', '| 1 |', '', '```', 'code', '```'].join(
        '\n',
      ),
    )
    const lineOf = (sel: string) => el.querySelector(sel)!.getAttribute('data-source-line')
    expect(lineOf('h1')).toBe('1')
    expect(lineOf('p')).toBe('3')
    expect(lineOf('li')).toBe('5')
    expect(lineOf('table')).toBe('7')
    expect(lineOf('pre')).toBe('11')
  })

  it('keeps only line numbers written in HTML', () => {
    const el = render('<p data-source-line="abc">a</p><p data-source-line="7">b</p>')
    const [p1, p2] = el.querySelectorAll('p')
    expect(p1!.hasAttribute('data-source-line')).toBe(false)
    expect(p2!.getAttribute('data-source-line')).toBe('7')
  })

  it('aligns table cells with align, not style', () => {
    const el = render('| a | b |\n|:-:|--:|\n| 1 | 2 |')
    for (const row of el.querySelectorAll('tr')) {
      const [c1, c2] = row.children
      expect(c1!.getAttribute('align')).toBe('center')
      expect(c2!.getAttribute('align')).toBe('right')
      expect(c1!.hasAttribute('style')).toBe(false)
      expect(c2!.hasAttribute('style')).toBe(false)
    }
  })
})

describe('keeping the view in place (V8)', () => {
  const boxes: BlockBox[] = [
    { line: 1, top: 0, bottom: 100 },
    { line: 5, top: 100, bottom: 300 },
    { line: 12, top: 300, bottom: 500 },
    { line: 20, top: 500, bottom: 700 },
  ]
  const prev = { scrollTop: 150, anchor: { line: 5, offset: 50 }, endLine: 19 }

  it('finds the top element and the last line in view', () => {
    expect(topAnchor(boxes, 150)).toEqual({ line: 5, offset: 50 })
    expect(topAnchor(boxes, 700)).toBeNull()
    expect(visibleEndLine(boxes, 150, 200, 25)).toBe(19)
    expect(visibleEndLine(boxes, 600, 200, 25)).toBe(25)
  })

  it('takes the innermost element across the top: the item, not its list', () => {
    const nested: BlockBox[] = [
      { line: 1, top: 0, bottom: 1000 },
      { line: 1, top: 0, bottom: 20 },
      { line: 60, top: 1180, bottom: 1200 },
    ]
    const list: BlockBox[] = [
      { line: 3, top: 0, bottom: 2000 },
      { line: 3, top: 0, bottom: 20 },
      { line: 60, top: 1140, bottom: 1160 },
      { line: 61, top: 1160, bottom: 1180 },
    ]
    expect(topAnchor(list, 1150)).toEqual({ line: 60, offset: 10 })
    expect(topAnchor(nested, 1000)).toEqual({ line: 60, offset: -180 })
  })

  it('stays when every change is below the view', () => {
    expect(scrollAfterChange(prev, 22, boxes, 25, 700, 200)).toBe(150)
  })

  it('keeps the top element at the top', () => {
    const moved = boxes.map((b) => (b.line === 5 ? { ...b, top: 160 } : b))
    expect(scrollAfterChange(prev, 3, moved, 25, 700, 200)).toBe(210)
  })

  it('goes to the end when the file is now shorter', () => {
    expect(scrollAfterChange(prev, 3, boxes, 4, 700, 200)).toBe(500)
  })
})
