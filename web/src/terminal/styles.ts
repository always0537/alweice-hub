export interface OwnStyles {
  document: Document
  remove(): void
}

const spans = HTMLSpanElement.prototype as Partial<HTMLSpanElement>
let spanUsers = 0

function setAttribute(this: HTMLSpanElement, name: string, value: string): void {
  if (name === 'style') this.style.cssText = value
  else Element.prototype.setAttribute.call(this, name, value)
}

/**
 * xterm.js 6.0.0 colors its characters with a `style` attribute, on spans it does not make with
 * `documentOverride`; the page's Content-Security-Policy blocks the attribute, but not `cssText`.
 */
function setSpanStylesAsAllowed(): () => void {
  spanUsers++
  spans.setAttribute = setAttribute
  return () => {
    spanUsers--
    if (spanUsers === 0) delete spans.setAttribute
  }
}

/** The page's Content-Security-Policy blocks a `<style>` made by a script, but not these sheets. */
export function constructedStyles(real: Document = document): OwnStyles {
  const sheets: CSSStyleSheet[] = []
  const leaveSpans = setSpanStylesAsAllowed()

  function styleElement(): HTMLElement {
    const sheet = new CSSStyleSheet()
    sheets.push(sheet)
    real.adoptedStyleSheets = [...real.adoptedStyleSheets, sheet]
    return Object.defineProperty(real.createElement('template'), 'textContent', {
      set: (css: string) => sheet.replaceSync(css),
    })
  }

  const createElement = (name: string, options?: ElementCreationOptions) =>
    name === 'style' ? styleElement() : real.createElement(name, options)

  return {
    document: new Proxy(real, {
      get(target, key) {
        if (key === 'createElement') return createElement
        const value: unknown = Reflect.get(target, key, target)
        return typeof value === 'function' ? value.bind(target) : value
      },
    }),
    remove() {
      leaveSpans()
      real.adoptedStyleSheets = real.adoptedStyleSheets.filter((s) => !sheets.includes(s))
    },
  }
}
