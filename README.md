# sallyport

Run desktop apps in [bubblejail](https://github.com/igo95862/bubblejail) sandboxes, with one short file per app.

On Wayland, a sandboxed app can still ask the compositor for your clipboard, your other windows or a fake keyboard. sallyport gives each app its own Wayland socket where those are hidden. If the compositor can't do that, the app doesn't start.

## Features

- Starts apps from the menu in their sandbox, with their links and files
- Hides your home folder, except for what you share
- Hides privileged Wayland interfaces
- Tests from inside the sandbox what an app can reach
- Can give an app its own network, or keep it out of Mullvad

## Requirements

- Linux with a compositor that supports `security-context-v1`, such as KWin or Sway
- bubblejail (tested with 0.10.4)
- Rust 1.89 or newer to build it
- `notify-send` to see errors when you start apps from the menu
- `slirp4netns` for `network = "private"`
- Mullvad VPN for `skip_vpn`

## Installation

```sh
cargo install --git https://github.com/Gur0v/sallyport
```

## Usage

Describe the app in `~/.config/sallyport/mpv.toml`:

```toml
command = ["/usr/bin/mpv"]
desktop = "mpv"
read = ["Downloads", "Music", "Pictures", "Videos"]
```

Then update the menu, so its entry opens the sandbox:

```sh
sallyport sync
```

Run `sync` again when you add, rename or remove an app, or when an update changes its menu entry.

| Command | What it does |
|---|---|
| `sallyport run APP [ARGS]` | Starts an app in its sandbox |
| `sallyport check APP` | Shows what an app can reach, tested from inside |
| `sallyport sync` | Makes the menu entries start the sandboxes |

`sallyport check mpv` prints:

```
mpv
  Network     yes, including programs on localhost
  Screen      only its own windows
  Keyboard    only in its own windows
  Camera      no
  Sound       yes, including the microphone
  Wallet      no
  Can read    ~/Downloads
              ~/Music
              ~/Pictures
              ~/Videos
```

## Configuration

Only `command` is required. The [apps](apps) folder has the files I use, as examples.

| Option | Default | What it does |
|---|---|---|
| `command` | | The program, plus any options it should always get |
| `desktop` | | Its menu entry in `/usr/share/applications`, without `.desktop` |
| `share` | `[]` | Folders in your home it can change |
| `read` | `[]` | Folders in your home it can only read |
| `network` | `"host"` | `"host"`, `"private"` for internet without your localhost, or `"none"` |
| `skip_vpn` | `false` | Starts it outside Mullvad |
| `wallet` | `false` | Lets it use your password wallet |
| `x11` | `false` | X11 instead of Wayland |
| `own` | `[]` | D-Bus names it can register, which some apps need for their tray icon |
| `notification_clicks` | `true` | Tells it when you click a notification |
| `activity` | | `"send"` lets it show what you're doing in Discord, `"receive"` is for Discord itself |
| `[bubblejail.NAME]` | | Turns on another bubblejail service, or `NAME = false` under `[bubblejail]` turns one off |

## Limitations

- With `network = "host"`, an app can reach every program that listens on localhost.
- Every app gets sound, which includes the microphone, plus the GPU, notifications and the desktop portals for things like screen sharing.
- Apps only see files in shared folders, even if you pick or drop one from somewhere else.
- An app with `wallet` can read every password in it.
- X11 apps can watch each other's windows and keys.
- Apps learn about clicks on all notifications, not just their own.
- An app that's still running keeps its old settings. After you quit it, give it about five seconds.
- Removing an app's file and running `sync` keeps its data, which is in `~/.local/share/bubblejail/instances`.

## Why the name?

It's a dumb name, I know. A sally port is a small guarded gate in a castle or prison wall, and sallyport decides what gets in and out of the bubblejail.

## License

[BSD 2-Clause](LICENSE)
