import ts from 'typescript'
import { expect, it } from 'vitest'

const sources = import.meta.glob<string>('../src/**/*.ts', {
  query: '?raw',
  import: 'default',
  eager: true,
})

function importsOf(path: string): string[] {
  const source = sources[path]
  if (source === undefined) throw new Error(`${path} is not a file this test can follow`)
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext },
  })
  return ts.preProcessFile(outputText).importedFiles.map(({ fileName }) => {
    if (!fileName.startsWith('.')) return fileName
    const file = new URL(fileName, `file:///${path.replace('../', '')}`).pathname
    return `..${file}${/\.\w+$/.test(file) ? '' : '.ts'}`
  })
}

function reachedFrom(entry: string): Set<string> {
  const reached = new Set([entry])
  for (const path of reached) {
    if (path.endsWith('.ts')) for (const next of importsOf(path)) reached.add(next)
  }
  return reached
}

it('the service worker does not reach Vue through what it imports', () => {
  const reached = [...reachedFrom('../src/sw/sw.ts')]
  expect(reached).toContain('../src/pluginFailures.ts')
  expect(reached).toContain('../src/paths.ts')
  expect(reached.filter((path) => /^@?vue\b|\.vue$/.test(path))).toEqual([])
})
