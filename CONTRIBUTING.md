# Contributing

## Setup

You need macOS 14 or later, [Rust](https://rustup.rs), the Xcode Command Line Tools and [mise](https://mise.jdx.dev).

```sh
mise trust && mise install
mise exec -- lefthook install   # runs the checks before each commit
mise run check                  # formatting, lint, Lua types and the tests
./build.sh --source             # build/Rexbox.app
```

To try your checkout in Rex, point an Amber spec at it. Amber doesn't build `path` plugins, so run `./build.sh --source` after each change, then **Rexbox: Quit** so the next key press starts the new app.

```lua
{ "ugurcancaykara/rexbox", path = "~/src/rexbox" },
```

## Tasks

| Task | What it does |
| --- | --- |
| `mise run fmt` | Formats Rust, Lua, and shell. |
| `mise run test` | Rust tests, then the Lua tests in `tests/`, which stub Rex. |
| `mise run lint` | Clippy with warnings as errors, and shellcheck. |
| `mise run types` | Lua Language Server diagnostics for `rex/rexbox.lua`. |

## Releasing

```sh
scripts/release.sh 0.2.0          # sets the version in Cargo.toml and README.md, commits, and tags v0.2.0
git push origin main v0.2.0
```

Pushing the tag builds one app for Apple silicon and Intel and publishes it as `Rexbox-0.2.0-macos.zip`. On that tag, `build.sh` downloads it instead of compiling.
