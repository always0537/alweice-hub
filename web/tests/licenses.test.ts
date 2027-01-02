import { describe as group, expect, it } from 'vitest'
// @ts-expect-error a script without types
import { describe, installedCopy, packagesIn } from '../scripts/licenses.mjs'

const MIT = 'MIT License\n\nCopyright (c) Someone\n'

const entry = (name: string, license: string | undefined, texts: string[]) => ({
  name,
  version: '1.0.0',
  license,
  source: `https://www.npmjs.com/package/${name}`,
  texts,
})

group('the licenses of the web app', () => {
  it('finds the packages in a source map', () => {
    const sources = [
      '../src/own.ts',
      '../../../node_modules/.pnpm/d3-array@3.2.4/node_modules/d3-array/src/a.js',
      '../../../node_modules/.pnpm/d3-array@3.2.4/node_modules/d3-array/src/b.js',
      '../../../node_modules/.pnpm/@iconify+utils@3.0.2/node_modules/@iconify/utils/lib/a.js',
      '../../../node_modules/.pnpm/a@1.0.0_b@2.0.0/node_modules/a/index.js',
      'webpack://LIB/node_modules/path-browserify/index.js',
    ]
    expect(packagesIn(sources)).toEqual([
      { name: 'd3-array', version: '3.2.4' },
      { name: '@iconify/utils', version: '3.0.2' },
      { name: 'a', version: '1.0.0' },
      { name: 'path-browserify', version: '' },
    ])
  })

  it('reads the license of the version that is shipped', () => {
    const packages = {
      'node_modules/d3-path': { version: '3.1.1' },
      'node_modules/d3-sankey/node_modules/d3-path': { version: '1.0.9' },
      'node_modules/other-d3-path': { version: '2.0.0' },
    }
    const copyOf = (version: string) => installedCopy(packages, 'd3-path', version)
    expect(copyOf('1.0.9')).toBe('node_modules/d3-sankey/node_modules/d3-path')
    expect(copyOf('3.1.0')).toBe('node_modules/d3-path')
    expect(copyOf('')).toBe('node_modules/d3-path')
    expect(copyOf('2.0.0')).toBeUndefined()
  })

  it('lists each package and each text once', () => {
    const wrapped = MIT.replace('(c) ', '(c)\r\n')
    const list: string = describe([
      entry('b', 'MIT', [wrapped]),
      entry('a', '(MPL-2.0 OR Apache-2.0)', [MIT, 'Another']),
      entry('b', 'MIT', [wrapped]),
    ])
    expect(list.match(/^(a|b) 1\.0\.0$/gm)).toEqual(['a 1.0.0', 'b 1.0.0'])
    expect(list.match(/Texts: .*/g)).toEqual(['Texts: 1, 2', 'Texts: 1'])
    expect(list.match(/Someone/g)).toHaveLength(1)
  })

  it('names everything to look at at once', () => {
    const packages = [
      entry('a', 'GPL-3.0', [MIT]),
      entry('b', 'MIT', []),
      entry('c', undefined, [MIT]),
    ]
    expect(() => describe(packages)).toThrow(
      /a 1\.0\.0: `GPL-3\.0` is not allowed yet\nb 1\.0\.0: there is no text of `MIT`\nc 1\.0\.0: it does not name its license$/,
    )
  })
})
