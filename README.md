<p align="center"><img src="assets/readme/banner.webp" alt="The word melven, with six furry pets sitting on its letters" width="100%"></p>

# Melven

A desktop app to talk to Claude, Antigravity, Codex, Ollama and OpenCode in one window, by typing or by voice.

**Available for Linux. Coming soon to macOS and Windows.**

Melven does not replace the agents. It runs the ones already installed on your computer, with your own account, and shows everything they do.

![A room with three agents, each one a glass orb in its own color](assets/readme/room-light.webp)

## What it does

- **Rooms.** Put up to five chats side by side, even from different projects. You see who is working, who has finished and who needs you.
- **Voice.** Hold <kbd>Ctrl</kbd> and the number of an agent, talk, and let go. It answers out loud, with its own voice. Ollama and OpenCode have no voice yet.
- **Overview.** A page you build by asking: say what you want to see, and an agent makes the card.
- **Projects.** Point a project at a folder. Its chats and rooms stay there.
- **Files, Git, browser and terminal.** They open beside the chat, so you can follow the work without leaving the window.
- **Orbs or pets.** Each agent has a color and a companion, in light or dark.

| Choose who you want to work with | Every project keeps its own chats |
| --- | --- |
| ![Four orbs: Claude, Antigravity, Codex and Ollama](assets/readme/picker.webp) | ![Project cards with their latest chats](assets/readme/home.webp) |

![The lines an agent changed in a file, shown beside the chat](assets/readme/changes.webp)

## Privacy and security

- Your chats stay in a folder on your computer that only your user can open. Melven has no account, no server and no telemetry.
- Once a day, Melven asks GitHub whether there is a new version. It sends nothing about you, and it downloads or restarts only when you click.
- Each agent talks to its own service, exactly as it does in the terminal, and asks for permission in the same way.
- Opening a folder never runs the programs that its Git settings ask for.
- The browser panel uses its own profile, separate from your browser. Downloads, uploads and permission requests are denied.

## Install

You need:

- A Linux system from 2022 or newer, such as Ubuntu 22.04, on a 64-bit Intel or AMD computer
- At least one agent installed and signed in: Claude Code, Antigravity CLI, Codex or Ollama. OpenCode is optional, and you install it yourself: Melven works with version 2
- PipeWire, to talk by voice
- Chrome, Chromium or Brave, for the browser panel

Download the AppImage from the [latest release](https://github.com/lukasnerozi/melven.ai.public/releases/latest), allow it to run and open it:

```sh
chmod +x Melven-*.AppImage
./Melven-*.AppImage
```

### Build from the source

You also need [Rust](https://rustup.rs) 1.100 or newer and the libraries listed in [CONTRIBUTING.md](CONTRIBUTING.md).

```sh
cargo build --release
target/release/melven
```

To open a folder directly, add its path to the command. Press <kbd>F1</kbd> in the app for help.

## Shortcuts

| Keys | What they do |
| --- | --- |
| <kbd>Ctrl</kbd> <kbd>1</kbd> to <kbd>5</kbd> | Choose an agent in the room. Hold to talk to it |
| <kbd>Ctrl</kbd> <kbd>K</kbd> | Search |
| <kbd>Ctrl</kbd> <kbd>G</kbd> | Go back to the projects |
| <kbd>/</kbd> | See the commands of Melven and of the agent |
| <kbd>Esc</kbd> | Stop the answer |

## Built with

Rust and [GPUI](https://www.gpui.rs), through GPUI Kit.

## License

[GPL-3.0](LICENSE). The libraries, fonts and icons it uses keep their own licenses, listed in [THIRD_PARTY.md](THIRD_PARTY.md). To help, read [CONTRIBUTING.md](CONTRIBUTING.md).

Melven is an independent project. It is not affiliated with or endorsed by Anthropic, Google, OpenAI, Ollama or Anomaly. Their names and logos belong to them.
