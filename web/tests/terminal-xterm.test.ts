import { Terminal } from '@xterm/xterm'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { openLink } from '../src/terminal/links'
import { leaveAnswersToHub } from '../src/terminal/quiet'
import { constructedStyles } from '../src/terminal/styles'
import { openXterm, type Xterm } from '../src/terminal/xterm'
import './harness'

const ASKED = {
  'the kind of terminal': '\x1b[c',
  'its version': '\x1b[>c',
  'its state': '\x1b[5n',
  'the place of the cursor': '\x1b[6n',
  'the place of the cursor, the DEC way': '\x1b[?6n',
  'an ANSI mode': '\x1b[4$p',
  'a DEC mode': '\x1b[?2004$p',
  'a setting': '\x1bP$qm\x1b\\',
}
const COLORS_ASKED = {
  'a color of the palette': '\x1b]4;1;?\x07',
  'the color of the text': '\x1b]10;?\x07',
  'the color behind it': '\x1b]11;?\x1b\\',
  'the color of the cursor': '\x1b]12;?\x07',
}

async function answersTo(asked: string, isQuiet: boolean): Promise<string[]> {
  const terminal = new Terminal({ allowProposedApi: true })
  if (isQuiet) leaveAnswersToHub(terminal)
  const sent: string[] = []
  terminal.onData((data) => sent.push(data))
  await new Promise<void>((done) => terminal.write(asked, done))
  terminal.dispose()
  return sent
}

describe('what a program asks of the terminal', () => {
  it.each(Object.entries(ASKED))('%s: only without this xterm.js answers', async (_, asked) => {
    expect(await answersTo(asked, false)).toHaveLength(1)
    expect(await answersTo(asked, true)).toEqual([])
  })

  it.each(Object.entries(COLORS_ASKED))('%s is taken, and a new color is not', async (_, asked) => {
    const terminal = new Terminal({ allowProposedApi: true })
    const reached: string[] = []
    const code = Number(/\d+/.exec(asked)![0])
    terminal.parser.registerOscHandler(code, (data) => {
      reached.push(data)
      return true
    })
    leaveAnswersToHub(terminal)
    const set = asked.replace('?', '#ff0000')
    await new Promise<void>((done) => terminal.write(asked + set, done))
    expect(reached).toHaveLength(1)
    expect(reached[0]).toContain('#ff0000')
    terminal.dispose()
  })
})

describe('the styles of xterm.js', () => {
  it('of one character are set in a way the page allows', () => {
    const setByAttribute = vi.spyOn(Element.prototype, 'setAttribute')
    const [one, two] = [constructedStyles(), constructedStyles()]
    one.remove()
    const span = document.createElement('span')
    span.setAttribute('style', 'color:#ff8800;')
    expect(span.style.color).toBe('rgb(255, 136, 0)')
    expect(setByAttribute).not.toHaveBeenCalled()
    span.setAttribute('role', 'note')
    expect(span.getAttribute('role')).toBe('note')

    two.remove()
    span.setAttribute('style', 'color:red;')
    expect(setByAttribute).toHaveBeenLastCalledWith('style', 'color:red;')
    setByAttribute.mockRestore()
  })

  it('go into sheets of the page, which go when the terminal goes', () => {
    const texts = new Map<object, string>()
    class FakeSheet {
      replaceSync(css: string) {
        texts.set(this, css)
      }
    }
    const kept = {} as CSSStyleSheet
    const page = document.implementation.createHTMLDocument()
    Object.defineProperty(page, 'adoptedStyleSheets', { value: [kept], writable: true })
    const before = globalThis.CSSStyleSheet
    globalThis.CSSStyleSheet = FakeSheet as unknown as typeof CSSStyleSheet
    try {
      const styles = constructedStyles(page)
      const style = styles.document.createElement('style')
      expect(style.tagName).not.toBe('STYLE')
      style.textContent = '.a {}'
      style.textContent = '.b {}'
      expect(page.adoptedStyleSheets.map((s) => texts.get(s))).toEqual([undefined, '.b {}'])
      expect(styles.document.createElement('div').ownerDocument).toBe(page)
      expect(styles.document instanceof Document).toBe(true)
      styles.remove()
      expect(page.adoptedStyleSheets).toEqual([kept])
    } finally {
      globalThis.CSSStyleSheet = before
    }
  })
})

describe('the keys and the clipboard', () => {
  let xterm: Xterm
  let typed: string[]
  const copyKey = vi.fn()
  const programCopies = vi.fn()
  const host = document.createElement('div')

  beforeEach(async () => {
    document.body.append(host)
    typed = []
    const data = (text: string) => typed.push(text)
    xterm = await openXterm(host, { data, copyKey, programCopies, selectionMoved: () => {} })
    xterm.setReadOnly(false)
  })
  afterEach(() => {
    xterm.dispose()
    host.remove()
    vi.restoreAllMocks()
    vi.clearAllMocks()
  })

  function press(key: string): { isTaken: boolean; isHeardOutside: boolean } {
    const heard = vi.fn()
    window.addEventListener('keydown', heard)
    const keyCode = key.toUpperCase().charCodeAt(0)
    const options = { key, keyCode, ctrlKey: true, bubbles: true, cancelable: true }
    const e = new KeyboardEvent('keydown', options)
    host.querySelector('textarea')!.dispatchEvent(e)
    window.removeEventListener('keydown', heard)
    return { isTaken: e.defaultPrevented, isHeardOutside: heard.mock.calls.length > 0 }
  }

  it("the keyboard of a phone doesn't change what is typed", () => {
    const { attributes } = host.querySelector('textarea')!
    const valueOf = (name: string) => attributes.getNamedItem(name)?.value
    expect(['autocapitalize', 'autocorrect', 'spellcheck'].map(valueOf)).toEqual(['off', 'off', 'false'])
  })

  it('Ctrl+C copies what is selected, and goes to the shell when nothing is', () => {
    press('c')
    expect(typed).toEqual(['\x03'])
    expect(copyKey).not.toHaveBeenCalled()

    vi.spyOn(Terminal.prototype, 'hasSelection').mockReturnValue(true)
    expect(press('c').isTaken).toBe(true)
    expect(copyKey).toHaveBeenCalledOnce()
    expect(typed).toEqual(['\x03'])
  })

  it('Ctrl+V is left to the browser, which then pastes', () => {
    expect(press('v').isTaken).toBe(false)
    expect(typed).toEqual([])
  })

  it('Ctrl+F goes to the shell, and not to the page', () => {
    expect(press('f')).toEqual({ isTaken: true, isHeardOutside: false })
    expect(typed).toEqual(['\x06'])
  })

  it('a program that copies is told of, and nothing is answered', async () => {
    await new Promise<void>((done) => xterm.write('\x1b]52;c;aGk=\x07\x1b]52;c;?\x07', done))
    expect(programCopies.mock.calls).toEqual([['c;aGk='], ['c;?']])
    expect(typed).toEqual([])
  })
})

describe('links', () => {
  it('open in a new tab that cannot reach this page, and only on the web', () => {
    const opened = vi.spyOn(window, 'open').mockReturnValue(null)
    openLink('https://example.com/a?b=1')
    openLink('http://example.com/')
    for (const address of ['javascript:alert(1)', 'file:///etc/passwd', 'not a link']) {
      openLink(address)
    }
    expect(opened.mock.calls).toEqual([
      ['https://example.com/a?b=1', '_blank', 'noopener'],
      ['http://example.com/', '_blank', 'noopener'],
    ])
    opened.mockRestore()
  })
})

describe('what is selected by touch', () => {
  const host = document.createElement('div')
  let xterm: Xterm
  const write = (text: string) => new Promise<void>((done) => xterm.write(text, done))

  beforeEach(async () => {
    document.body.append(host)
    const nothing = () => {}
    const on = { data: nothing, copyKey: nothing, programCopies: nothing, selectionMoved: nothing }
    xterm = await openXterm(host, on)
    xterm.startOver({ cols: 10, rows: 5 })
    const screen = host.querySelector('.xterm-screen')!
    screen.getBoundingClientRect = () => new DOMRect(0, 0, 100, 100)
  })
  afterEach(() => {
    xterm.dispose()
    host.remove()
  })

  const at = (column: number, row: number) => [column * 10 + 5, row * 20 + 10] as const

  it.each([
    ['a word between spaces', 'ab cde f', at(4, 0), 'cde'],
    ['a path', '(/tmp/a.b)', at(3, 0), '/tmp/a.b'],
    ['a word that goes on in the next line', 'ls /tmp/one/two', at(2, 1), '/tmp/one/two'],
    ['a word before a wide character that did not fit', '/ab/cdefg中文/x', at(2, 0), '/ab/cdefg中文/x'],
    ['a word after a wide character that did not fit', '/ab/cdefg中文/x', at(5, 1), '/ab/cdefg中文/x'],
    ['the right half of a wide character', 'a 中文 b', at(5, 0), '中文'],
    ['nothing but a space', 'ab cd', at(2, 0), ' '],
  ])('is %s', async (_, text, [x, y], selected) => {
    await write(text)
    xterm.selectWordAt(x, y)
    expect(xterm.selection()).toBe(selected)
    expect(xterm.selectionBox() === null).toBe(selected === ' ')
  })

  it('goes from the first word to where the finger is, both ways, also below a program that takes the mouse', async () => {
    await write('\x1b[?1000hone two\r\nab 中文')
    xterm.selectWordAt(...at(5, 0))
    xterm.selectTo(...at(3, 1))
    expect(xterm.selection()).toBe('two\nab 中')
    xterm.selectTo(...at(1, 0))
    expect(xterm.selection()).toBe('ne two')
    expect(xterm.selectionBox()).toEqual({ left: 10, top: 0, bottom: 20 })
  })
})
