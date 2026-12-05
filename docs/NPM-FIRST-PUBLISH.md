# First npm publish and trusted publishing

The release workflow (`.github/workflows/release.yml`, job `npm`) publishes
six packages on every `v*` tag. npm trusted publishing (OIDC from GitHub
Actions, no token) can only be set up on a package that already exists, so
the owner publishes each package once by hand, as a `0.0.0` placeholder, and
then names this repository's workflow as its trusted publisher. After that,
tags publish with no secret.

The six packages:

| Package | What it holds |
|---|---|
| `@iron_adamant/libellus` | The launcher: `libellus` and `libellus-mcp` bins, `mcpName` `io.github.IronAdamant/libellus` |
| `@iron_adamant/libellus-linux-x64` | Linux x64 binaries |
| `@iron_adamant/libellus-linux-arm64` | Linux arm64 binaries |
| `@iron_adamant/libellus-darwin-x64` | macOS Intel binaries |
| `@iron_adamant/libellus-darwin-arm64` | macOS Apple Silicon binaries |
| `@iron_adamant/libellus-windows-x64` | Windows x64 binaries |

Do this once, on a Mac, signed in to npm as an owner of the `@iron_adamant`
scope (`npm whoami` prints the account). Do not run it from inside the
repository: the placeholders are built in a temporary folder.

## 1. Make the six placeholders

```sh
work="$(mktemp -d)"
cd "$work"
for p in libellus libellus-linux-x64 libellus-linux-arm64 \
         libellus-darwin-x64 libellus-darwin-arm64 libellus-windows-x64; do
  mkdir "$p"
  cat > "$p/package.json" <<JSON
{
  "name": "@iron_adamant/$p",
  "version": "0.0.0",
  "description": "Placeholder for trusted publishing setup. Use a later version.",
  "license": "MIT",
  "repository": {
    "type": "git",
    "url": "git+https://github.com/IronAdamant/Libellus.git"
  }
}
JSON
done
ls
```

The placeholders have no `bin` and no `optionalDependencies`, so installing
`0.0.0` by mistake does nothing.

## 2. Publish each placeholder

Still in `$work`. Each command opens the browser for npm's web sign-in (and
two-factor check); finish it there and the publish completes. `script` gives
npm the terminal it wants for that prompt; `< /dev/null` stops it waiting on
the keyboard. The `./` prefix keeps npm from reading the folder name as a
GitHub repository.

```sh
script -q /dev/null npm publish --access public --auth-type=web ./libellus-linux-x64 < /dev/null
script -q /dev/null npm publish --access public --auth-type=web ./libellus-linux-arm64 < /dev/null
script -q /dev/null npm publish --access public --auth-type=web ./libellus-darwin-x64 < /dev/null
script -q /dev/null npm publish --access public --auth-type=web ./libellus-darwin-arm64 < /dev/null
script -q /dev/null npm publish --access public --auth-type=web ./libellus-windows-x64 < /dev/null
script -q /dev/null npm publish --access public --auth-type=web ./libellus < /dev/null
```

(`script -q /dev/null <command>` is the macOS form. On Linux it is
`script -q -c "<command>" /dev/null`.)

Check all six exist:

```sh
for p in libellus libellus-linux-x64 libellus-linux-arm64 \
         libellus-darwin-x64 libellus-darwin-arm64 libellus-windows-x64; do
  npm view "@iron_adamant/$p" version
done
```

Each prints `0.0.0`.

## 3. Name the release workflow as each package's trusted publisher

```sh
npx -y npm@latest trust github @iron_adamant/libellus --file release.yml --repository IronAdamant/Libellus --allow-publish --yes
npx -y npm@latest trust github @iron_adamant/libellus-linux-x64 --file release.yml --repository IronAdamant/Libellus --allow-publish --yes
npx -y npm@latest trust github @iron_adamant/libellus-linux-arm64 --file release.yml --repository IronAdamant/Libellus --allow-publish --yes
npx -y npm@latest trust github @iron_adamant/libellus-darwin-x64 --file release.yml --repository IronAdamant/Libellus --allow-publish --yes
npx -y npm@latest trust github @iron_adamant/libellus-darwin-arm64 --file release.yml --repository IronAdamant/Libellus --allow-publish --yes
npx -y npm@latest trust github @iron_adamant/libellus-windows-x64 --file release.yml --repository IronAdamant/Libellus --allow-publish --yes
```

`--file` is the workflow file name only, not its path. The package page on
npmjs.com, under Settings, then shows the trusted publisher.

## 4. Release

- Leave the repository secret `NPM_TOKEN` unset (or delete it). When it is
  set the workflow publishes with it instead, and a stale token overrides
  OIDC and fails with E404.
- Push the `v1.7.0` tag. The workflow builds the five binaries, publishes the
  GitHub Release, publishes the five platform packages and then the launcher
  (all `--provenance`), waits until npm serves the launcher's version, and
  lists `server.json` in the MCP Registry. The registry needs no setup: its
  login is GitHub OIDC for the `io.github.IronAdamant` namespace.
- If the tag was pushed before step 3 was done, the GitHub Release is
  already there: run the workflow by hand (Actions, Release, Run workflow)
  with the tag, such as `v1.7.0`. That runs only the npm and MCP Registry
  jobs, against the release's own archives.

Remove the temporary folder afterwards: `rm -rf "$work"`.
