# Frontend (upstream Sonarr v4 web UI)

This directory holds the web UI source of upstream
[Sonarr](https://github.com/Sonarr/Sonarr), taken from the stable v4 branch
(`main`) at commit
**`bc54afbdd0e38bdb0fca4785fcf7d7a6af77bf9a`** (2026-10-12, API v3,
database schema 217).

It is licensed under the **GNU General Public License v3.0**, like upstream
and like this repository (see [`../LICENSE`](../LICENSE)). Copyright Team
Sonarr and contributors.

## Layout

The directory mirrors upstream's repository root so that upstream's build
configuration works without changes (its webpack, PostCSS and Babel configs
resolve paths such as `frontend/src/...` relative to the working directory):

```
frontend/
  package.json  yarn.lock  tsconfig.json  .yarnrc   <- upstream repository root files
  frontend/                                         <- upstream frontend/ (src, build, typings, configs)
  _output/UI/                                       <- build output (git-ignored)
  node_modules/                                     <- (git-ignored)
```

Two upstream files are modified, and nothing else:

- `frontend/src/login.html`: a redesigned sign-in page (same form fields).
- `frontend/src/System/Status/MoreInfo/MoreInfo.tsx`: the *More Info* links on System → Status point at this project instead of upstream's support channels.

`package.json` and `yarn.lock` also carry newer dependency versions than
upstream's, for security advisories only (no source changes): `lodash`,
`moment`, `qs`, `postcss`, `webpack`, `@babel/core`, `rimraf` and
`terser-webpack-plugin` are bumped in `package.json`, and the affected
transitive packages are re-resolved in `yarn.lock` within the ranges upstream
already allows. One `resolutions` entry moves `postcss-url`'s `minimatch` from
3.0 to 3.1. Check with `yarn audit`; what it still lists (postcss 6, css-what,
glob 7, minimatch 9, color-string) has no compatible fixed release and runs
only while building or linting.

## Building

Node 20+ and yarn 1.x:

```sh
cd frontend
yarn install --frozen-lockfile
yarn build --env production     # upstream's production build (build.sh does the same)
```

The bundle lands in `frontend/_output/UI` (`index.html`, `login.html`,
`index-<hash>.js` and chunks, `Content/`). Without `--env production` webpack
builds an unminified development bundle.

## Serving it

The server looks for the bundle in `<directory of the sonarr binary>/UI`, as
upstream does. For development, point it at the build output instead:

```sh
SONARR_UI_FOLDER=$PWD/frontend/_output/UI cargo run -p sonarr
```

The Docker image builds the UI in a Node stage and copies it to
`/app/sonarr/bin/UI`.

## Updating

1. Check out the wanted upstream commit of the `main` (v4) branch.
2. Replace `package.json`, `yarn.lock`, `tsconfig.json`, `.yarnrc` and the
   `frontend/` subdirectory here with upstream's copies, e.g.
   `git -C <upstream> archive HEAD package.json yarn.lock tsconfig.json .yarnrc frontend | tar -x -C frontend`
   after deleting the old files.
3. Update the commit hash above, rebuild and check the UI against the server.
