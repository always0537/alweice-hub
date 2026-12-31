import type { Terminal } from '@xterm/xterm'

const COLOR_CODES = [4, 10, 11, 12]

/** The Hub answers what programs ask of the terminal; a second answer would show up as typed. */
export function answerNothing({ parser }: Terminal): void {
  const taken = () => true
  parser.registerCsiHandler({ final: 'c' }, taken)
  parser.registerCsiHandler({ prefix: '>', final: 'c' }, taken)
  parser.registerCsiHandler({ final: 'n' }, taken)
  parser.registerCsiHandler({ prefix: '?', final: 'n' }, taken)
  parser.registerCsiHandler({ intermediates: '$', final: 'p' }, taken)
  parser.registerCsiHandler({ prefix: '?', intermediates: '$', final: 'p' }, taken)
  parser.registerDcsHandler({ intermediates: '$', final: 'q' }, taken)
  for (const code of COLOR_CODES) {
    parser.registerOscHandler(code, (data) => data.split(';').includes('?'))
  }
}
