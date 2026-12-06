#!/usr/bin/env node
// ES5 only, so any Node that can run npm can load it.
'use strict';

var childProcess = require('child_process');
var fs = require('fs');
var path = require('path');

var SUPPORTED = { 'win32-x64': 'alweice-hub.exe', 'linux-x64': 'alweice-hub', 'linux-arm64': 'alweice-hub' };

function main() {
  var key = process.platform + '-' + process.arch;
  if (!Object.prototype.hasOwnProperty.call(SUPPORTED, key)) {
    process.stderr.write('Alweice Hub runs on Windows x64, Linux x64 and Linux arm64 (this is ' + key + ').\n');
    process.exitCode = 1;
    return;
  }
  var exe = path.join(__dirname, '..', 'native', key, SUPPORTED[key]);
  if (process.platform === 'linux') {
    // npm does not always keep the executable bit of files that are not "bin" entries.
    try {
      fs.accessSync(exe, fs.constants.X_OK);
    } catch (e) {
      try {
        fs.chmodSync(exe, 493);
      } catch (ignored) {
        // spawnSync below reports the problem.
      }
    }
  }
  var r = childProcess.spawnSync(exe, process.argv.slice(2), { stdio: 'inherit' });
  if (r.error) {
    process.stderr.write('Cannot run ' + exe + ': ' + r.error.message + '\n');
    process.exitCode = 1;
    return;
  }
  if (r.signal) {
    process.exitCode = 1;
    return;
  }
  process.exitCode = r.status;
}

main();
