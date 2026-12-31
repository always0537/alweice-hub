import { Terminal } from '@xterm/xterm'
import { describe, expect, it, vi } from 'vitest'
import { answerNothing } from '../src/terminal/quiet'
import { constructedStyles } from '../src/terminal/styles'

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
  if (isQuiet) answerNothing(terminal)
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
    answerNothing(terminal)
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
