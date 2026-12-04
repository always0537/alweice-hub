# Decisions

Things Alweice Hub deliberately does not do, and why.

- **The npm package has no install scripts** (`preinstall`, `install`, `postinstall`). npm's docs say "If the script exits with a code other than 0, then this will abort the process" and "You should almost never have to explicitly set a preinstall or install script" (https://docs.npmjs.com/cli/v11/using-npm/scripts), and npm 12 "will no longer execute `preinstall`, `install`, or `postinstall` scripts from dependencies unless they are explicitly allowed in your project" (https://github.blog/changelog/2026-06-24-upcoming-breaking-changes-for-npm-v12/). Registering the login item is an explicit `alweice-hub install` instead.
- **There is no `open` command**: the core has no web UI.
