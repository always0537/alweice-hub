# Recorded ssh stderr

What `ssh` printed to stderr, byte for byte; the file name is `<case>.<exit code>.txt`. Recorded
on 2026-12-14 against the sshd container (`crates/hub-ssh/tests/sshd`, OpenSSH 9.6p1 Ubuntu),
each run with `-F <empty file>`, `-o BatchMode=yes -o ConnectTimeout=3` and its own
`UserKnownHostsFile`:

- `win32/`: `C:\Windows\System32\OpenSSH\ssh.exe`, `OpenSSH_for_Windows_9.5p2, LibreSSL 3.8.2`,
  on Windows 11 (build 26300, zh-TW: the resolver's own text is in code page 950).
- `linux/`: `OpenSSH_9.6p1 Ubuntu-3ubuntu13.20` in a second container of the same image.

| Case | Run |
| :--- | :--- |
| `resolve` | `nonexistent-host.invalid` |
| `refused` | port 1 of a host with nothing listening there |
| `timeout` | `10.255.255.1` (nothing answers) |
| `auth` | `pwuser` (password only) with `BatchMode=yes` |
| `changed` | `HostKeyAlias=alweice-test`, `StrictHostKeyChecking=yes`, a known_hosts line for the alias with another key |
| `unknown` | the same with an empty known_hosts |
| `remote` | `sh -c 'nonexistent-cmd'` |
| `forward_busy` | `-L 127.0.0.1:<port>:…` on a port already in use, `ExitOnForwardFailure=no`; ssh goes on and exits 0 |
| `server_alive` | `ServerAliveInterval=4`, `ServerAliveCountMax=2`, then `docker network disconnect` of the sshd container |
