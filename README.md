# Alweice Hub

A personal hub for working across machines: a lightweight core (an npm package that listens on 127.0.0.1 only) and an Electron desktop app that embeds it. Being rebuilt from scratch; the repository is currently a skeleton, and the previous version is on the `legacy` branch.

## Development

Requires Node.js 24 or later. The repository is an npm workspace with two packages, `core/` and `desktop/`; run everything from the root:

```bash
npm ci
npm run build
npm run typecheck
npm test
```
