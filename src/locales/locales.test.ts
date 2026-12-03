import { describe, expect, it } from 'vitest';
import en from './en';
import zhTW from './zh-TW';

function flatten(o: object, prefix = ''): Record<string, string> {
  return Object.entries(o).reduce<Record<string, string>>((acc, [k, v]) => {
    const key = prefix ? `${prefix}.${k}` : k;
    return typeof v === 'string' ? { ...acc, [key]: v } : { ...acc, ...flatten(v as object, key) };
  }, {});
}

describe('locales', () => {
  it('have the same keys', () => {
    expect(Object.keys(flatten(zhTW)).sort()).toEqual(Object.keys(flatten(en)).sort());
  });

  // vue-i18n reads | as plural forms and @ as a linked message
  it('avoid vue-i18n syntax characters', () => {
    for (const [name, messages] of Object.entries({ en, zhTW })) {
      const bad = Object.entries(flatten(messages)).filter(([, v]) => /[|@]/.test(v));
      expect(bad, name).toEqual([]);
    }
  });
});
