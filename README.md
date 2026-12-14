<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/readme-header-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/readme-header-light.png">
    <img src="assets/brand/readme-header-light.png" alt="Rexbox">
  </picture>
</p>

<p align="center">
  A music player for <a href="https://www.superlogical.com/rex">Rex</a> that plays your folders of songs in the background, one key away.<br>
  <em>Rex is Latin for king. Rexbox is the king's jukebox.</em>
</p>

<p align="center">
  I mix music as a hobby and keep my playlists as folders on my Mac. I made Rexbox to play them while I work in Rex. Enjoy! 🎧
</p>

<h4 align="center">
  <a href="#-install">Install</a>
  ·
  <a href="#-quick-start">Quick start</a>
  ·
  <a href="#-usage">Usage</a>
  ·
  <a href="#-configuration">Configure</a>
</h4>

<p align="center">
  <a href="https://github.com/ugurcancaykara/rexbox/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/ugurcancaykara/rexbox?style=for-the-badge&color=C9CBFF&labelColor=302D41"></a>
  <a href="https://github.com/ugurcancaykara/rexbox/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/ugurcancaykara/rexbox/ci.yml?style=for-the-badge&label=CI&color=a6da95&labelColor=302D41"></a>
  <a href="#-requirements"><img alt="macOS 14+" src="https://img.shields.io/badge/macOS-14%2B-C9CBFF?style=for-the-badge&labelColor=302D41"></a>
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/github/license/ugurcancaykara/rexbox?style=for-the-badge&color=ee999f&labelColor=302D41"></a>
</p>

<p align="center">
  <img src="assets/panel.png" width="452" alt="The Rexbox player: the song playing, its progress and controls, and the list of the playlist's songs below">
</p>

## ✨ Features

- 📂 **Folders are playlists**: choose your music folder once. Every folder of songs in it, down to three levels, is a playlist.
- 🔍 **Vim keys and fuzzy search**: move with `j` and `k`, search with `/`.
- 🖱 **Works as a remote**: click its buttons and rows, and the keys stay in Rex.
- 🎛 **Control Center and media keys**: Now Playing shows the song and its cover, and the play and skip keys work.
- 🫥 **Out of the way**: no Dock icon, hidden while another app is in front, paused when the screen locks.
- 🎙 **Quiet for calls**: when another app starts recording from the microphone, for a call or a voice message, the music pauses, and it plays again once no app records. Dictation apps record too, so dictating pauses it as well.

## 📋 Requirements

- macOS 14 or later, on Apple silicon or Intel, with Rex on the same Mac
- Songs in MP3, AAC or Apple Lossless (`.m4a`), FLAC, WAV or AIFF

## 📦 Install

#### Via [Amber](https://github.com/rawnly/amber)

```lua
amber.setup({
  plugins = {
    { "ugurcancaykara/rexbox", version = "^0.1.1", build = "./build.sh" },
  },
})
```

Then reload the config and install:

```sh
rex config reload
amber install
```

With `version` set, `build.sh` downloads that release's app, so you don't need Rust. Without `version`, Amber follows `main` and `build.sh` compiles the app, which needs [Rust](https://rustup.rs) and takes a few minutes.

#### Without Amber

```sh
curl -fsSL https://raw.githubusercontent.com/ugurcancaykara/rexbox/main/install.sh | sh
```

It needs `git`, and puts the latest release in `~/.local/share/rex/rexbox`. Load it from your Rex config (`~/.config/rex/init.lua`), then run `rex config reload`:

```lua
dofile(os.getenv("HOME") .. "/.local/share/rex/rexbox/rex/rexbox.lua").setup()
```

To update, run the `curl` command again.

## 🚀 Quick start

1. In Rex, press <kbd>cmd</kbd>+<kbd>&#96;</kbd>. The first time, the folder chooser opens in `~/Music`. Choose the folder your playlists are in.
2. The player opens on its list of playlists. Move to one with `j` and `k`, and press <kbd>enter</kbd> to play it.
3. Press <kbd>cmd</kbd>+<kbd>&#96;</kbd> to hide the player. The music keeps playing.

With nothing playing, the key asks for a playlist in the command palette instead.

> [!NOTE]
> macOS asks before an app reads `~/Desktop`, `~/Documents` or `~/Downloads`. If your music is in one of them, allow Rexbox when it asks.

## 💻 Usage

### Keys

The player has the keys after <kbd>cmd</kbd>+<kbd>&#96;</kbd>, or after a click on it anywhere but a button or a row. A thin border shows when it has them.

| Key | Action |
| --- | --- |
| <kbd>space</kbd> | Pause or play |
| `l` `h`, <kbd>→</kbd> <kbd>←</kbd> | Next or previous song. Hold to seek 5 seconds at a time |
| `+` `-`, or <kbd>↑</kbd> <kbd>↓</kbd> with the list closed | Volume |
| `o` | Open or close the list |
| `j` `k`, <kbd>↓</kbd> <kbd>↑</kbd> | Move in the list. Counts work, like `10j` |
| `gg` `G` | First and last row |
| <kbd>ctrl</kbd>+<kbd>d</kbd> <kbd>ctrl</kbd>+<kbd>u</kbd> | Half a page down, up |
| <kbd>tab</kbd> | Switch between the playlist's songs and the playlists |
| <kbd>enter</kbd> | Play the row and give the keys back to Rex |
| `/` | Search. <kbd>tab</kbd>, <kbd>↓</kbd> or <kbd>ctrl</kbd>+<kbd>n</kbd> moves down, <kbd>esc</kbd> ends the search |
| <kbd>esc</kbd> | Give the keys back to Rex and leave the player up |
| <kbd>cmd</kbd>+<kbd>&#96;</kbd>, <kbd>cmd</kbd>+<kbd>w</kbd> | Hide the player |

Drop a song on the player to play its folder from that song. Drop a folder of songs to play it, or a folder of playlists to add it as a music folder.

### Rex actions

The command palette lists every action under "Rexbox:". To bind one to a key, use its name: `rexbox_toggle`, `rexbox_choose`, `rexbox_browse`, `rexbox_add_folder`, `rexbox_remove_folder` or `rexbox_quit`.

### Menu bar

The ♪ icon in the menu bar shows what's playing, with Play, Next, Previous, Show Player, Add a Music Folder… and Quit Rexbox.

## 🔧 Configuration

Set options with `opts` in the plugin spec, for example `opts = { key = "ctrl+cmd+m" }`. Without Amber, pass them to `setup()`, as in `setup({ key = "ctrl+cmd+m" })`.

| Option | Default | Meaning |
| --- | --- | --- |
| `key` | ``"cmd+`"`` | The Rex key that shows and hides the player. `false` binds nothing, so you can bind `rexbox_toggle` yourself. |
| `app` | `build/Rexbox.app` in the plugin folder | Where `Rexbox.app` is, if you keep it elsewhere. `~/` expands to your home folder. |

Use a single key, like `shift+ctrl+cmd+m`. A sequence like `ctrl+b>c` or a physical key like `[Backquote]` works in Rex, but can't hide the player while the player has the keys.

Rexbox keeps its music folders in `~/Library/Application Support/rexbox/settings.json`, and its log in `~/Library/Caches/rexbox/rexbox.log`, which starts fresh at each launch.

## 🩺 Troubleshooting

| Problem | Fix |
| --- | --- |
| The key does nothing | `rex keymap \| grep rexbox` shows the binding. If another app takes the key, set `key` to another one. |
| Amber reports `unbuilt` | The build hasn't run for this commit. Run `amber build ugurcancaykara/rexbox`. Between releases it compiles, so check that `cargo` is on your `PATH`. |
| macOS asks for folder access again | The app has no developer ID, so macOS asks again after each update or rebuild. Allow it. |
| A song is skipped | It couldn't be decoded. The log names the file and the reason. |
| An update changed nothing | The old app is still running. Run **Rexbox: Quit**, then press the key. |

## 🚧 Limitations

Rexbox plays local files only, always shuffled and on repeat.

## 🤝 Contributing

Setup, tasks and the release steps are in [CONTRIBUTING.md](CONTRIBUTING.md).

## 🧱 Built with

[GPUI](https://gpui.rs) for the player, [rodio](https://github.com/RustAudio/rodio) for playback, [souvlaki](https://github.com/Sinono3/souvlaki) for Control Center and the media keys, [lofty](https://github.com/Serial-ATA/lofty-rs) for tags and covers, and [tray-icon](https://github.com/tauri-apps/tray-icon) for the menu bar.

## 📄 License

[Apache License 2.0](LICENSE).
