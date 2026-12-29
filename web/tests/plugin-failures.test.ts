// What a notice says of why a plugin could not be updated or a marketplace not be checked (PRD-67).
import { describe, expect, it } from 'vitest'
import { noticeReason, type NoticeWhy } from '../src/pluginFailures'

const why = (code: string, over: Partial<NoticeWhy> = {}): NoticeWhy => ({
  code,
  message: 'the core said',
  ...over,
})
const blocked = (reason: NoticeWhy['blocked'], extras: string[] = []) =>
  why('CANT_INSTALL', { blocked: reason, extras })

describe('noticeReason', () => {
  it.each<[string, 'update' | 'check', NoticeWhy, string, string]>([
    [
      'a check: the line of git or the Hub alone',
      'check',
      why('DOWNLOAD_FAILED', { message: 'fatal: repository not found' }),
      'this computer',
      'fatal: repository not found',
    ],
    ['a check, whatever the code', 'check', why('INTERNAL'), 'dev-box', 'the core said'],
    [
      'more in it',
      'update',
      blocked('extras', ['hooks']),
      'this computer',
      "A newer version can't be installed: it also has hooks.",
    ],
    [
      'shared files',
      'update',
      blocked('extras', ['shared files']),
      'this computer',
      "A newer version can't be installed: its skills share files outside their folders.",
    ],
    [
      'settings',
      'update',
      blocked('settings'),
      'this computer',
      "A newer version can't be installed: it needs settings.",
    ],
    [
      'other plugins',
      'update',
      blocked('dependencies'),
      'this computer',
      "A newer version can't be installed: it needs other plugins.",
    ],
    [
      'nothing in it',
      'update',
      blocked('empty'),
      'this computer',
      "A newer version can't be installed: it has no skills or MCP servers.",
    ],
    [
      'its source',
      'update',
      blocked('source'),
      'this computer',
      "A newer version can't be installed: this source type isn't supported.",
    ],
    [
      'unreadable',
      'update',
      blocked('unreadable'),
      'this computer',
      "A newer version can't be installed: couldn't read this plugin.",
    ],
    [
      'agents, a line each',
      'update',
      why('AGENTS_FAILED', {
        failures: [
          { agent: 'Codex', message: 'no such folder' },
          { agent: 'Claude Code', message: 'not signed in' },
        ],
      }),
      'this computer',
      'Codex: no such folder\nClaude Code: not signed in',
    ],
    [
      'files in use',
      'update',
      why('IN_USE'),
      'this computer',
      'Some of its files are in use. End the conversations that use it, then try again.',
    ],
    ['an internal error', 'update', why('INTERNAL'), 'this computer', "Couldn't update it: the core said"],
    ['a code nobody knows here', 'update', why('NEW_CODE'), 'this computer', 'the core said'],
    [
      'a download, with what git said under it',
      'update',
      why('DOWNLOAD_FAILED', { message: 'fatal: timed out' }),
      'this computer',
      "Couldn't download it. Check the address, and that Git on this computer can read this repository.\nfatal: timed out",
    ],
    [
      'a download on another machine',
      'update',
      why('DOWNLOAD_FAILED', { message: 'fatal: timed out' }),
      'dev-box',
      "Couldn't download it. Check the address, and that Git on dev-box can read this repository.\nfatal: timed out",
    ],
    [
      'no Git on another machine',
      'update',
      why('GIT_NOT_FOUND'),
      'dev-box',
      "Git isn't installed on dev-box.",
    ],
  ])('why, as the page says it: %s', (_name, kind, reason, machineName, said) => {
    expect(noticeReason(kind, reason, machineName)).toBe(said)
  })
})
