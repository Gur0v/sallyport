# sallyport

I run my desktop apps in [bubblejail](https://github.com/igo95862/bubblejail) sandboxes. sallyport lets me describe each one in a few lines and takes care of the rest.

It also closes a hole. On Wayland, a sandboxed app can still ask KWin for things like your clipboard, your other windows or a fake keyboard. sallyport gives each app its own Wayland socket where those are hidden. If the compositor can't do that, the app doesn't start.

## Setup

You need bubblejail, Rust 1.89 or newer and a compositor with `security-context-v1`, such as KWin or Sway.

```sh
cargo install --git https://github.com/Gur0v/sallyport
```

## Adding an app

Put a file in `~/.config/sallyport`. This is my `mpv.toml`:

```toml
command = ["/usr/bin/mpv"]
desktop = "mpv"
read = ["Downloads", "Music", "Pictures", "Videos"]
```

Then run `sallyport sync`, and the menu entry opens mpv in its sandbox. To undo it, delete the file and sync again. My other apps are in [apps](apps).

`sallyport check mpv` shows what mpv can reach, tested from inside the sandbox:

```
network    yes
screen     Wayland, only its own windows
keyboards  no
camera     no
wallet     no
files
  read   ~/Music
  read   ~/Videos
  read   ~/Pictures
  read   ~/Downloads
```

## Options

| Option | What it does |
|---|---|
| `command` | The program, plus any options it should always get |
| `desktop` | Its menu entry in `/usr/share/applications`, without `.desktop` |
| `share` | Folders in your home it can change |
| `read` | Folders in your home it can only read |
| `wallet` | Lets it use your password wallet |
| `activity` | `"send"` lets it show what you're doing in Discord, `"receive"` is for Discord itself |
| `offline` | No network |
| `x11` | X11 instead of Wayland |
| `own` | D-Bus names it can register |
| `skip_vpn` | Starts it outside Mullvad |
| `notification_clicks` | `false` for apps like Viber that open whenever you click on any notification |
| `[bubblejail.NAME]` | Turns on any other bubblejail service |

Every app gets sound, the GPU, notifications, a tray icon and file dialogs. Everything else in your home stays hidden.

## Good to know

- An app with `wallet` can read every password in it.
- X11 apps can watch each other's windows and keys, so only use `x11` for apps that need it.
- Sound includes the microphone.
- Changes apply the next time the app starts.
