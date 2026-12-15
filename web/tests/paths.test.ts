// The address and the notification tag of a conversation of any machine (PRD-34), and how a
// folder's path splits (PRD-36).
import { describe, expect, it } from 'vitest'
import { baseName, noticeTag, parentName, sessionPath, splitFolder } from '../src/paths'

describe('sessionPath', () => {
  it("is this machine's address or another machine's", () => {
    expect(sessionPath('local', 'S1')).toBe('/sessions/S1')
    expect(sessionPath('a', 'S1')).toBe('/m/a/sessions/S1')
  })

  it('encodes both parts', () => {
    expect(sessionPath('a b', 'S/1')).toBe('/m/a%20b/sessions/S%2F1')
    expect(sessionPath('local', 'S/1')).toBe('/sessions/S%2F1')
  })
})

describe('noticeTag', () => {
  it("is this machine's tag or another machine's, not encoded", () => {
    expect(noticeTag('local', 'S1')).toBe('session-S1')
    expect(noticeTag('a', 'S1')).toBe('session-a:S1')
    expect(noticeTag('a b', 'S/1')).toBe('session-a b:S/1')
  })
})

describe('splitFolder', () => {
  const split = (p: string) => {
    const { name, parent } = splitFolder(p)
    return [name, parent]
  }

  it('splitFolder splits at the last separator', () => {
    expect(split('D:\\work\\repo')).toEqual(['repo', 'D:\\work'])
    expect(split('/home/u/proj')).toEqual(['proj', '/home/u'])
    expect(split('D:/work/repo')).toEqual(['repo', 'D:/work'])
    expect(split('D:\\work\\repo\\')).toEqual(['repo', 'D:\\work'])
    expect(split('/home/u/proj/')).toEqual(['proj', '/home/u'])
  })

  it('splitFolder keeps a root whole', () => {
    for (const root of ['C:\\', 'C:/', '/', '\\\\server\\share']) {
      expect(split(root)).toEqual([root, ''])
    }
    expect(split('C:\\a')).toEqual(['a', 'C:\\'])
    expect(split('C:/a')).toEqual(['a', 'C:/'])
    expect(split('/a')).toEqual(['a', '/'])
    expect(split('\\\\server\\share\\a')).toEqual(['a', '\\\\server\\share'])
    expect(split('\\\\server\\share\\a\\b')).toEqual(['b', '\\\\server\\share\\a'])
  })
})

describe('baseName', () => {
  it('baseName keeps what the sidebar showed', () => {
    expect(baseName('C:\\')).toBe('C:')
    expect(baseName('/')).toBe('/')
    expect(baseName('D:\\work\\repo\\')).toBe('repo')
    expect(parentName('D:\\work\\repo')).toBe('work')
    expect(parentName('/repo')).toBeNull()
  })
})
