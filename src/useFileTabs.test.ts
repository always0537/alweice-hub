// @vitest-environment happy-dom
import { nextTick } from 'vue';
import { beforeEach, describe, expect, it } from 'vitest';
import { resetFileTabs, useFileTabs } from './useFileTabs';

beforeEach(resetFileTabs);

describe('useFileTabs', () => {
  it('opens a file in front', () => {
    const f = useFileTabs();
    f.open('local:D:\\a.md');
    expect(f.state.active).toBe('local:D:\\a.md');
    expect(f.state.tabs).toEqual([{ key: 'local:D:\\a.md', pinned: false }]);
  });

  it('goes back to the conversation when the last tab closes', () => {
    const f = useFileTabs();
    f.open('a', true);
    f.open('b', true);
    f.close('b');
    expect(f.state.active).toBe('a');
    f.close('a');
    expect(f.state.active).toBeNull();
    expect(f.state.tabs).toEqual([]);
  });

  it('pins a preview tab', () => {
    const f = useFileTabs();
    f.open('a');
    f.pin('a');
    f.open('b');
    expect(f.state.tabs.map((t) => t.key)).toEqual(['a', 'b']);
  });

  it('toggles and expands folders', () => {
    const f = useFileTabs();
    f.toggleFolder('src');
    expect(f.state.expanded.has('src')).toBe(true);
    f.toggleFolder('src');
    expect(f.state.expanded.has('src')).toBe(false);
    f.expand(['a', 'b']);
    expect([...f.state.expanded]).toEqual(['a', 'b']);
  });

  it('saves tabs, folders, root and the panel to localStorage', async () => {
    const f = useFileTabs();
    f.open('local:/srv/a.md', true);
    f.expand(['local:/srv']);
    f.setRoot({ machineId: 'local', path: '/srv' });
    f.state.panelOpen = true;
    await nextTick();
    expect(JSON.parse(localStorage.getItem('alweice-agent-hub-files')!)).toEqual({
      tabs: [{ key: 'local:/srv/a.md', pinned: true }],
      active: 'local:/srv/a.md',
      expanded: ['local:/srv'],
      root: { machineId: 'local', path: '/srv' },
      panelOpen: true,
    });
  });
});
