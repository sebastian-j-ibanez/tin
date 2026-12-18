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
./build.sh install
```

By default, tin installs under `~/.local`. For a system-wide install, run `sudo PREFIX=/usr/local ./build.sh install`. Run `./build.sh` without arguments for help. Set `BINARY` to install a different executable or `DESTDIR` to stage files for packaging.

## Features & Settings

Import an `.rdp` file or enter connection settings manually.

- **Profiles**: Save and switch between connections.
- **RD Gateway**: Enter a gateway in **Network** to choose RPC, HTTP, or Auto. By default tin always uses the configured gateway. **Try direct first** contacts the server directly and uses the gateway only if the direct TCP connection cannot be established. Certificate or sign-in failures do not trigger fallback.
- **Desktop**: Adjust resolution, scaling, sound, and clipboard sharing.
- **Launcher**: Customize the theme, font, and tray icon. Turn on **Minimize to tray on connection** to hide the launcher when the remote desktop window appears. This is off by default and requires a system tray. Click the tray icon to reopen tin.

Enter gateway passwords as written, including commas, quotes and backslashes. For an imported profile that uses Windows gateway defaults, choose a route in **Network** before connecting. Leave load balance information empty unless your deployment requires a routing token.

For IPv6 gateways, use `2001:db8::1` for the default port or `[2001:db8::1]:8443` for a custom port. Use either `DOMAIN\username` or the separate Domain field.

### Saved passwords and older versions

Changing the server, account or gateway clears autofilled passwords. To replace the old keyring entry, enter new passwords, select **Remember** and save. To remove remembered passwords, open the original profile, turn off **Remember** and save. Saving unrelated settings leaves unreadable keyring entries alone.

## Uninstall

Run this from the project directory.

```sh
./build.sh uninstall
```

Use the same `PREFIX` and `DESTDIR` you used for installation.

To remove a system-wide install under `/usr/local`, run `sudo PREFIX=/usr/local ./build.sh uninstall`. This removes the executable, desktop entries, and icons. Your profiles, preferences, and keyring credentials are preserved.

## License

See [LICENSE](LICENSE) for copyright details.
