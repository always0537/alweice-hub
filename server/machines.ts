import { hostname } from 'node:os';
import { UserError } from './errors.ts';
import { localHost } from './host/local.ts';
import type { HostOps } from './host/types.ts';
import type { Machine } from '../src/types.ts';

interface RegisteredMachine extends Machine {
  host: HostOps;
}

const machines: RegisteredMachine[] = [{ id: 'local', name: hostname(), address: hostname(), local: true, color: '#6E9BD1', host: localHost }];

export const listMachines = (): Machine[] => machines.map(({ id, name, address, local, color }) => ({ id, name, address, local, color }));

export function getMachine(id: string): RegisteredMachine {
  const m = machines.find((x) => x.id === id);
  if (!m) throw new UserError(404, 'error.machineNotFound', { id });
  return m;
}
