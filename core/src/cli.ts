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

main(process.argv.slice(2)).then(
  (code) => {
    if (code >= 0) exit(code);
  },
  (e: unknown) => {
    console.error(e instanceof Error ? e.message : String(e));
    exit(1);
  },
);
