# Contributing

Bug reports and small fixes are welcome. For a new feature, open an issue first, so we can agree on it before you write the code.

## Build and test

You need Rust 1.100 or newer, `git` and the development files of `libxkbcommon` and `fontconfig`.

```sh
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
```

To build with X11 support, add `--features x11`. It also needs the development files of `libxkbcommon-x11`.

## Conventions

- Use what the agent already offers instead of building a copy of it.
- No `unsafe` code.
- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org): `feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `ci:`, `chore:`.
- Clippy passes without warnings, and a bug fix comes with a test when it can.
- The text people see in the app is in English. Most code comments are in Portuguese for now; new ones can be in English.
- Colors, shadows and shared components live in `src/ds.rs`.

## Where things are

| Path | What it holds |
| --- | --- |
| `src/main.rs` | The window, the chats and the messages |
| `src/term.rs` | The agents, each one in a hidden terminal (`src/pty.rs`) |
| `src/backend.rs` | Ollama and the list of models |
| `src/opencode.rs` | OpenCode, over the Agent Client Protocol |
| `src/store.rs` | Chats, projects and workspaces on disk |
| `src/files/`, `src/changes/` | The files, Git and terminal panel |
| `src/live.rs` | The browser panel |
| `src/room/`, `src/pets/` | Rooms, orbs and pets |

By contributing, you agree that your work is released under the [GPL-3.0](LICENSE).
