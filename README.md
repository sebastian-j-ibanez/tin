<h1 align="center">
  <img src="assets/tin.gif" alt="tin" width="264" height="120">
</h1>

A Remote Desktop GUI for `FreeRDP` on Linux.

Intended to be a convenient wrapper around `FreeRDP` without needing the terminal.

![Tin’s Network tab showing the profile sidebar, remote server, RD Gateway, and session routing settings](assets/tin-ui.png)

## Dependencies

Install on Arch/CachyOS:

```sh
# Install Arch packages.
sudo pacman -S --needed base-devel rustup freerdp fontconfig libxkbcommon-x11 vulkan-icd-loader xdg-desktop-portal
# Install stable Rust toolchain.
rustup default stable
```

## Build & Install

> Make sure `~/.local/bin` is on your desktop session’s `PATH`.

1. Clone repo.

```sh
git clone https://github.com/sebastian-j-ibanez/tin.git
cd tin
```

2. Build and install.

```sh
./build.sh build
PREFIX="$HOME/.local" ./build.sh install
```

Running `./build.sh` alone builds the release binary. The install step uses that binary unless you set `BINARY` to another path. Set `DESTDIR` to stage files under a packaging directory.

## Features & Settings

Import an `.rdp` file or enter a server in **Network**. Add your username and password in **Credentials**, then click **Connect**.

- **Profiles**: Save and switch between connections.
- **Desktop**: Adjust resolution, scaling, sound, and clipboard sharing.
- **Launcher**: Customize the theme, font, and tray icon. Turn on **Minimize to tray on connection** to hide the launcher when the remote desktop window appears. This is off by default and requires a system tray. Click the tray icon to reopen tin.

## Uninstall

Run this from the project directory.

```sh
PREFIX="$HOME/.local" ./build.sh uninstall
```

Use the same `PREFIX` and `DESTDIR` you used for installation.

To remove a system-wide install under the default `/usr/local`, run `sudo ./build.sh uninstall`. This removes the executable, desktop entries, and icons. Your profiles, preferences, and keyring credentials are preserved.

## License

See [LICENSE](LICENSE) for copyright details.
