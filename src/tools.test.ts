// @vitest-environment happy-dom
import { beforeEach, describe, expect, it } from 'vitest';
import { i18n } from './i18n';
import { toolIcon, toolTarget, toolVerb } from './tools';

beforeEach(() => {
  i18n.global.locale.value = 'en';
});

describe('tool display', () => {
  it('names Claude tools by verb and shows their target field', () => {
    const tool = { name: 'Bash', input: { command: 'npm test' } };
    expect(toolVerb(tool)).toBe(i18n.global.t('tool.verb.execute'));
    expect(toolTarget(tool)).toBe('npm test');
    expect(toolIcon(tool)).toBe('terminal');
  });

  it('uses the ACP kind and title', () => {
    const tool = { name: 'read_file', toolKind: 'read', title: 'README.md', input: { path: 'x' } };
    expect(toolVerb(tool)).toBe(i18n.global.t('tool.verb.read'));
    expect(toolTarget(tool)).toBe('README.md');
    expect(toolIcon(tool)).toBe('file');
  });

  it('falls back to the tool name for unknown tools', () => {
    const tool = { name: 'mcp__x__do', input: {} };
    expect(toolVerb(tool)).toBe('mcp__x__do');
    expect(toolTarget(tool)).toBe('');
    expect(toolIcon(tool)).toBe('bolt');
  });

  it('follows the interface language', () => {
    const en = toolVerb({ name: 'Read' });
    i18n.global.locale.value = 'zh-TW';
    expect(toolVerb({ name: 'Read' })).not.toBe(en);
  });
});
