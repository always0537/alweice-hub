// @vitest-environment happy-dom
import { describe, expect, it } from 'vitest';
import { i18n } from './i18n';
import { sessionTitle } from './sessions';

describe('sessionTitle', () => {
  it('prefers the Hub name, then the title, then untitled', () => {
    expect(sessionTitle({ name: 'mine', title: 'auto' })).toBe('mine');
    expect(sessionTitle({ name: null, title: 'auto' })).toBe('auto');
    expect(sessionTitle({ title: null })).toBe(i18n.global.t('session.untitled'));
  });
});
