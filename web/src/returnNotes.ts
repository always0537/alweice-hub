import type { ReturnNote } from './api'
import { texts } from './texts'

const withPeriod = (why: string) => (why.endsWith('.') ? why : `${why}.`)

function lineOf({ kind, name, why }: ReturnNote): string[] {
  switch (kind) {
    case 'mode':
      return [texts.modeNotSetBack(name, withPeriod(why))]
    case 'model':
      return [texts.modelNotSetBack(name, withPeriod(why))]
    case 'effort':
      return [texts.effortNotSetBack(name, withPeriod(why))]
    case 'quota':
      return [texts.notAskedToGoOn(why)]
    default:
      return []
  }
}

export const returnLines = (notes: readonly ReturnNote[]): string[] => notes.flatMap(lineOf)
