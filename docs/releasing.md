# Releasing

A release publishes `@alweice0537/alweice-hub` to npm. There is no GitHub Release yet.

## Steps

1. Change `[workspace.package] version` in the root `Cargo.toml`, and the same version in `npm/package.json`, `desktop/src-tauri/tauri.conf.json` and `desktop/ui/package.json`. `cargo xtask check-versions` must pass.
2. Merge that change into `master` through a PR.
3. Push a tag `v<version>` (for example `v0.2.0`) on that commit of `master`.

## What `.github/workflows/release.yml` does

1. `verify`: the tag is `v<major>.<minor>.<patch>` (pre-release tags such as `v1.0.0-beta.1` are not released), the tagged commit is on `origin/master`, and `cargo xtask check-versions --tag <tag>` passes. Any failure stops the release with the reason.
2. `check`: the same checks as a PR (`ci.yml`).
3. `build-win`, `build-linux-x64`, `build-linux-arm64`: build on native runners (Windows x64; Linux x64 and arm64 with musl, statically linked) and smoke-test each executable (`version`, `start`, `status`, `stop`; on Linux inside an `ubuntu:20.04` container; on Windows also that nothing depends on the VC++ runtime).
4. `pack`: `cargo xtask npm-assemble` builds the package with `buildCommit` set to the tagged commit and checks its exact file list.
5. `npm-smoke`: installs that same tarball with `npm i -g` on all three platforms and smoke-tests it, including installing another version while the core runs.
6. `publish`: `cargo xtask npm-decision`, then `npm publish --access public --provenance` with npm trusted publishing (no npm token).

A PR that changes `release.yml`, `npm/` or `xtask/` runs steps 1 to 5 (step 4 adds `npm publish --dry-run` to list the package contents) and skips `publish`.

## When it fails

Fix the cause if it is in the code (that needs a new version and tag), or open the failed run and use **Re-run all jobs**. Do not use "Re-run failed jobs": artifact names carry the attempt number, so jobs that are not re-run leave nothing for the new attempt and `pack` fails. A re-run of all jobs builds everything again and then:

- publishes when the version is not on npm yet;
- skips publishing when npm already has the version from the same commit (`buildCommit`);
- fails when npm has the version from a different commit, naming both commits.

## Repository variables

- `SKIP_NPM` = `true`: run everything but the npm decision and publish steps.
- `NPM_DRY_RUN` = `true`: run `npm publish --dry-run` instead of publishing.

## Trusted publishing

npm accepts publishes only from the workflow file `release.yml` of `always0537/alweice-hub` (configured on npmjs.com). Do not rename the file. `publish` is the only job with `id-token: write`, and it runs only for pushed `v*` tags.

After a release, run the **npm install check** workflow (`gh workflow run npm-install-check.yml -f version=<version>`) to install the published package from npm on all three platforms.
