import type { Msg } from '../src/types.ts';

/** An error caused by the user's input. `key` points into the browser's locale files. */
export class UserError extends Error {
  status: number;
  msg: Msg;
  constructor(status: number, key: string, params?: Msg['params']) {
    super(key);
    this.status = status;
    this.msg = { key, params };
  }
}
