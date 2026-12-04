import { describe, expect, it } from 'vitest';
import { noDesktop } from './no-desktop.ts';

describe('noDesktop', () => {
  it('is true in an SSH session on Windows and macOS', async () => {
    expect(await noDesktop({ SSH_CONNECTION: '10.0.0.2 50000 10.0.0.1 22' }, 'win32')).toBe(true);
    expect(await noDesktop({ SSH_TTY: '/dev/ttys001' }, 'darwin')).toBe(true);
  });

  it('is false on Windows without SSH', async () => {
    expect(await noDesktop({}, 'win32')).toBe(false);
  });

  it('follows DISPLAY and WAYLAND_DISPLAY on Linux', async () => {
    expect(await noDesktop({}, 'linux')).toBe(true);
    expect(await noDesktop({ DISPLAY: ':0' }, 'linux')).toBe(false);
    expect(await noDesktop({ WAYLAND_DISPLAY: 'wayland-0' }, 'linux')).toBe(false);
  });
});
