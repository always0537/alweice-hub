import { main } from './commands.ts';

// process.exit can cut off output still queued for a pipe (e.g. `status --json | node ...`)
function exit(code: number) {
  let pending = 2;
  const done = () => {
    if (--pending === 0) process.exit(code);
  };
  process.stdout.write('', done);
  process.stderr.write('', done);
}

// _update-check runs detached with nobody to end it: it ends within 20 s whatever hangs
if (process.argv[2] === '_update-check') setTimeout(() => process.exit(0), 20000).unref();

main(process.argv.slice(2)).then(
  (code) => {
    if (code >= 0) exit(code);
  },
  (e: unknown) => {
    console.error(e instanceof Error ? e.message : String(e));
    exit(1);
  },
);
