import { readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'

const web = resolve(import.meta.dirname, '..')

const ALLOWED = [
  'Apache-2.0',
  'BSD-2-Clause',
  'BSD-3-Clause',
  'ISC',
  'MIT',
  'MPL-2.0',
  'OFL-1.1',
  'Unlicense',
]

const BUILD_LISTS = ['licenses-app.json', 'licenses-sw.json']

const FILES_WITH_PACKAGES_IN_THEM = [
  { name: 'mermaid', maps: ['mermaid.min.js.map'] },
  { name: '@mermaid-js/parser', maps: ['mermaid-parser.core.mjs.map', 'chunks/mermaid-parser.core'] },
  { name: 'chart.js', maps: ['chart.umd.min.js.map'] },
]

const IN_THE_STYLES = ['tailwindcss']

const IN_OTHER_PACKAGES = {
  '@xterm/xterm': ['vscode'],
  langium: ['vscode-uri'],
  roughjs: ['hachure-fill', 'path-data-parser', 'points-on-curve', 'points-on-path'],
}

const NOT_INSTALLED = {
  '@chevrotain/gast': { license: 'Apache-2.0', file: 'chevrotain.txt' },
  '@chevrotain/regexp-to-ast': { license: 'Apache-2.0', file: 'chevrotain.txt' },
  '@chevrotain/utils': { license: 'Apache-2.0', file: 'chevrotain.txt' },
  chevrotain: { license: 'Apache-2.0', file: 'chevrotain.txt' },
  'chevrotain-allstar': { license: 'MIT', file: 'chevrotain-allstar.txt' },
  fastdom: { license: 'MIT', file: 'fastdom.txt' },
  'js-yaml': { license: 'MIT', file: 'js-yaml.txt' },
  khroma: { license: 'MIT' },
  langium: { license: 'MIT', file: 'langium.txt' },
  'path-browserify': { license: 'MIT', file: 'path-browserify.txt' },
  vscode: { license: 'MIT', file: 'vscode.txt', source: 'https://github.com/microsoft/vscode' },
  'vscode-jsonrpc': { license: 'MIT', file: 'vscode-languageserver.txt' },
  'vscode-languageserver-protocol': { license: 'MIT', file: 'vscode-languageserver.txt' },
  'vscode-languageserver-textdocument': { license: 'MIT', file: 'vscode-languageserver.txt' },
  'vscode-languageserver-types': { license: 'MIT', file: 'vscode-languageserver.txt' },
}

export function packagesIn(sources) {
  const found = new Map()
  for (const source of sources) {
    const after = source.split('node_modules/').at(-1)
    if (after === source) continue
    const name = after.split('/', after.startsWith('@') ? 2 : 1).join('/')
    const version = source.split('.pnpm/')[1]?.split('/')[0].match(/^.[^@]*@([^_]+)/)?.[1] ?? ''
    found.set(`${name} ${version}`, { name, version })
  }
  return [...found.values()]
}

export function describe(packages) {
  const problems = []
  const texts = new Map()
  const entries = new Map(packages.map((p) => [`${p.name} ${p.version}`.trim(), p]))
  let list = ''
  for (const [title, { license, source, texts: own }] of [...entries].sort(([a], [b]) =>
    a < b ? -1 : 1,
  )) {
    const words = (license ?? '').split(/[\s()]+/).filter((w) => !['', 'OR', 'AND'].includes(w))
    if (words.length === 0) problems.push(`${title}: it does not name its license`)
    for (const word of words) {
      if (!ALLOWED.includes(word)) problems.push(`${title}: \`${word}\` is not allowed yet`)
    }
    if (own.length === 0) problems.push(`${title}: there is no text of \`${license}\``)
    const numbers = own.map((text) => {
      const key = text.split(/\s+/).join(' ').trim()
      if (!texts.has(key)) texts.set(key, { number: texts.size + 1, text: clean(text) })
      return texts.get(key).number
    })
    list += `${title}\n  License: ${license}\n  Source code: ${source}\n  Texts: ${numbers.join(', ')}\n\n`
  }
  if (problems.length > 0) {
    throw new Error(
      `licenses to look at, see "Licenses of packages" in AGENTS.md:\n${problems.join('\n')}`,
    )
  }
  const line = '='.repeat(80)
  const all = [...texts.values()].map((t) => `\n${line}\nText ${t.number}\n${line}\n\n${t.text}\n`)
  return (
    'The web app of Alweice Hub is built from the open-source packages in this list. The numbers\n' +
    'after "Texts" lead to the texts of their licenses below. The alweice-hub executable has its\n' +
    `own list: alweice-hub licenses\n\n\n${list}${all.join('')}`
  )
}

const clean = (text) => text.replaceAll('\r\n', '\n').trimEnd()

const readJson = (file) => JSON.parse(readFileSync(file, 'utf8'))

const lock = readJson(join(web, 'package-lock.json')).packages

export function installedCopy(packages, name, version) {
  const copies = Object.keys(packages)
    .filter((folder) => folder.endsWith(`node_modules/${name}`))
    .sort((a, b) => a.length - b.length)
  const major = (v) => v.split('.')[0]
  return (
    copies.find((folder) => !version || packages[folder].version === version) ??
    copies.find((folder) => major(packages[folder].version) === major(version))
  )
}

function readPackage(name, version) {
  const copy = installedCopy(lock, name, version)
  const folder = copy && join(web, copy)
  const installed = folder ? readJson(join(folder, 'package.json')) : null
  const known = NOT_INSTALLED[name]
  const own = installed === null ? [] : readdirSync(folder).filter(isLicense)
  const files = own.map((file) => join(folder, file))
  if (files.length === 0 && known?.file) files.push(join(web, 'licenses', known.file))
  return {
    name,
    version: version || (installed?.version ?? ''),
    license: installed?.license ?? known?.license,
    source: known?.source ?? `https://www.npmjs.com/package/${name}`,
    texts: files.map((file) => readFileSync(file, 'utf8')),
  }
}

const isLicense = (file) => /^(licen[cs]e|copying|notice)/i.test(file) && !/js$/.test(file)

function sourcesOf({ name, maps }) {
  const files = maps.flatMap((map) => {
    const path = join(web, 'node_modules', name, 'dist', map)
    return map.endsWith('.map')
      ? [path]
      : readdirSync(path).filter((f) => f.endsWith('.map')).map((f) => join(path, f))
  })
  return files.flatMap((file) => readJson(file).sources)
}

function main() {
  const dist = join(web, 'dist')
  const lists = BUILD_LISTS.map((file) => join(dist, file))
  const bundled = lists.flatMap(readJson).map(({ name, version }) => readPackage(name, version))
  const inFiles = FILES_WITH_PACKAGES_IN_THEM.flatMap((file) => [
    readPackage(file.name),
    ...packagesIn(sourcesOf(file)).map(({ name, version }) => readPackage(name, version)),
  ])
  const found = [...bundled, ...inFiles]
  const inThem = found.flatMap(({ name }) => IN_OTHER_PACKAGES[name] ?? [])
  const others = [...IN_THE_STYLES, ...inThem].map((name) => readPackage(name))
  const text = describe([...found, ...others])
  writeFileSync(join(dist, 'THIRD-PARTY-LICENSES.txt'), text)
  for (const list of lists) rmSync(list)
}

if (process.argv[1] && realpathSync(process.argv[1]) === import.meta.filename) main()
