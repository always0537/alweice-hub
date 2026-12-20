// Paths on a machine (PRD-37): one key for every spelling, joining, the folder above, the name.
import { describe, expect, it } from 'vitest'
import type { MachineView } from '../src/api'
import { baseName, joinPath, parentOf, pathKey } from '../src/files/path'
import { machinesState } from '../src/machines'
import { useFakeCore } from './harness'

useFakeCore()

const machine = (id: string, os: 'linux' | 'windows'): MachineView => ({
  id,
  name: id,
  target: `wc@${id}`,
  os,
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.9.0',
  remoteApi: 1,
})

function withMachines() {
  machinesState.list = [machine('win', 'windows'), machine('lin', 'linux')]
}

describe('pathKey', () => {
  it('ignores case and the separator on Windows only', () => {
    withMachines()
    expect(pathKey('win', 'C:\\Users\\A\\x.md')).toBe(pathKey('win', 'c:/users/a/X.MD'))
    expect(pathKey('lin', '/a/X')).not.toBe(pathKey('lin', '/a/x'))
  })

  it('names the machine', () => {
    withMachines()
    machinesState.list = [...machinesState.list, machine('lin2', 'linux')]
    expect(pathKey('lin', '/a/b')).not.toBe(pathKey('lin2', '/a/b'))
  })

  it('drops a trailing separator, but not from a root', () => {
    withMachines()
    expect(pathKey('lin', '/a/b/')).toBe(pathKey('lin', '/a/b'))
    expect(pathKey('win', 'C:\\w\\')).toBe(pathKey('win', 'C:\\w'))
    expect(pathKey('lin', '/')).toBe('lin\u0000/')
    expect(pathKey('win', 'C:\\')).toBe('win\u0000c:\\')
    expect(pathKey('win', '\\\\server\\share\\')).toBe('win\u0000\\\\server\\share\\')
  })

  it('keeps the case while the OS is not known', () => {
    machinesState.localOs = null
    expect(pathKey('local', '/a/X')).not.toBe(pathKey('local', '/a/x'))
    expect(pathKey('local', 'C:\\w\\')).toBe(pathKey('local', 'C:\\w'))
    expect(pathKey('local', '/a/')).toBe(pathKey('local', '/a'))
    machinesState.localOs = 'windows'
    expect(pathKey('local', 'C:\\W')).toBe(pathKey('local', 'c:/w'))
  })
})

describe('joinPath', () => {
  it('works out . and ..', () => {
    withMachines()
    expect(joinPath('lin', '/a/b', '../c/./d.md')).toBe('/a/c/d.md')
    expect(joinPath('lin', '/a', '../../x')).toBe('/x')
    expect(joinPath('win', 'C:\\w', 'src\\x.ts')).toBe('C:\\w\\src\\x.ts')
    expect(joinPath('win', 'C:\\w\\a', '../b/c.ts')).toBe('C:\\w\\b\\c.ts')
  })

  it('gives an absolute path back as it is', () => {
    withMachines()
    expect(joinPath('lin', '/a', '/etc/hosts')).toBe('/etc/hosts')
    expect(joinPath('win', 'C:\\w', 'D:\\x.txt')).toBe('D:\\x.txt')
    expect(joinPath('win', 'C:\\w', 'D:/x.txt')).toBe('D:/x.txt')
    expect(joinPath('win', 'C:\\w', '\\\\srv\\share\\x')).toBe('\\\\srv\\share\\x')
  })

  it("uses the base's separator while the OS is not known", () => {
    machinesState.localOs = null
    expect(joinPath('local', '/a/b', 'c')).toBe('/a/b/c')
    expect(joinPath('local', 'C:\\w', 'c')).toBe('C:\\w\\c')
  })
})

describe('parentOf and baseName', () => {
  it('stops at a root', () => {
    withMachines()
    expect(parentOf('lin', '/')).toBeNull()
    expect(parentOf('win', 'C:\\')).toBeNull()
    expect(parentOf('lin', '/a/b')).toBe('/a')
    expect(parentOf('lin', '/a')).toBe('/')
    expect(parentOf('win', 'C:\\a')).toBe('C:\\')
    expect(parentOf('win', 'C:\\a\\b\\')).toBe('C:\\a')
  })

  it('takes the last name', () => {
    withMachines()
    expect(baseName('win', 'C:\\a\\b.txt')).toBe('b.txt')
    expect(baseName('win', 'C:/a/b.txt')).toBe('b.txt')
    expect(baseName('lin', '/a/b.txt')).toBe('b.txt')
    expect(baseName('lin', '/a/dir/')).toBe('dir')
  })
})
