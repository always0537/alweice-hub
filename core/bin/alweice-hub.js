#!/usr/bin/env node
// Loaded by any Node version: no optional chaining, ??, or top-level await before the version check
import { tooOld } from './check-node.js';

if (tooOld(process.versions.node)) {
  process.stderr.write('Alweice Hub needs Node.js 24 or later (this is ' + process.versions.node + ').\n');
  process.exitCode = 1;
} else {
  import('../dist/cli.js');
}
