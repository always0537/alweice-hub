import { randomUUID } from 'node:crypto';
import { hostname } from 'node:os';
import { UserError } from './errors.ts';
import { localHost } from './host/local.ts';
import type { HostOps } from './host/types.ts';
import { remoteStatus, type Remote } from './remote/deploy.ts';
import { parseTarget, type SshTarget } from './remote/ssh.ts';
import { db } from './storage.ts';
import type { Machine, MachineOs } from '../src/types.ts';

interface RegisteredMachine extends Machine {
  host: HostOps;
}

const local: RegisteredMachine = { id: 'local', name: hostname(), address: hostname(), local: true, color: '#6E9BD1', host: localHost };
const COLORS = ['#D19A66', '#98C379', '#C678DD', '#56B6C2', '#E5C07B', '#E06C75'];
const NAME_MAX = 40;
const OSES: MachineOs[] = ['linux', 'darwin', 'windows'];

type Row = { id: string; name: string; target: string; port: number | null; os: MachineOs; color: string };

const remoteRows = () => db.prepare('SELECT id, name, target, port, os, color FROM machines ORDER BY created_at').all() as Row[];

const toMachine = (r: Row): Machine => ({
  id: r.id,
  name: r.name,
  address: r.target.replace(/^.*@/, ''),
  color: r.color,
  ssh: { target: r.target, port: r.port, os: r.os },
});

export const listMachines = (): Machine[] => [
  { id: local.id, name: local.name, address: local.address, local: true, color: local.color },
  ...remoteRows().map(toMachine),
];

/** A machine whose files and agents this Hub can reach directly */
export function getMachine(id: string): RegisteredMachine {
  if (id === local.id) return local;
  if (remoteRows().some((r) => r.id === id)) throw new UserError(409, 'error.remoteNotConnected');
  throw new UserError(404, 'error.machineNotFound', { id });
}

export function getRemote(id: string): Machine & { ssh: Remote } {
  const row = remoteRows().find((r) => r.id === id);
  if (!row) throw new UserError(404, 'error.machineNotFound', { id });
  return toMachine(row) as Machine & { ssh: Remote };
}

/** Host names ignore case; user names are kept as typed; an unset port only equals another unset one */
export function sameTarget(a: SshTarget, b: SshTarget): boolean {
  const key = (t: string) => {
    const i = t.lastIndexOf('@');
    return t.slice(0, i + 1) + t.slice(i + 1).toLowerCase();
  };
  return key(a.target) === key(b.target) && a.port === b.port;
}

/** The first color no machine has yet, cycling once all are taken */
export function nextColor(used: string[]): string {
  return COLORS.find((c) => !used.includes(c)) ?? COLORS[used.length % COLORS.length];
}

/** Saved only once the machine answers over SSH with the operating system chosen for it */
export async function addMachine(input: Record<string, unknown>, check: (r: Remote) => Promise<unknown> = remoteStatus): Promise<Machine> {
  const ssh = parseTarget(input.target, input.port);
  const os = OSES.find((o) => o === input.os);
  if (!os) throw new UserError(400, 'error.badMachineOs');
  const taken = () => {
    if (remoteRows().some((r) => sameTarget(r, ssh))) throw new UserError(409, 'error.machineTaken', { target: ssh.target });
  };
  taken();
  const given = typeof input.name === 'string' ? input.name.trim() : '';
  if (given.length > NAME_MAX) throw new UserError(400, 'error.nameTooLong', { max: NAME_MAX });
  const name = given || ssh.target.replace(/^.*@/, '').slice(0, NAME_MAX);

  await check({ ...ssh, os });
  taken();
  const row: Row = { id: `m-${randomUUID().slice(0, 8)}`, name, target: ssh.target, port: ssh.port, os, color: nextColor(remoteRows().map((r) => r.color)) };
  db.prepare('INSERT INTO machines (id, name, target, port, os, color, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)').run(
    row.id,
    row.name,
    row.target,
    row.port,
    row.os,
    row.color,
    Date.now(),
  );
  return toMachine(row);
}

/** Only forgets the machine here; whatever is installed on it stays */
export function removeMachine(id: string) {
  getRemote(id);
  const used = db.prepare('SELECT COUNT(*) AS n FROM profiles WHERE machine_id = ?').get(id) as { n: number };
  if (used.n > 0) throw new UserError(409, 'error.machineInUse');
  db.prepare('DELETE FROM machines WHERE id = ?').run(id);
}
