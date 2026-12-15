<h1 align="center">
  <img src="assets/tin.gif" alt="tin" width="264" height="120">
</h1>

A virtual desktop launcher for `FreeRDP` on Linux. Intended to be a convenient way of using `FreeRDP` without opening the terminal.

## Run

Requires Rust, the native libraries needed by GPUI's Linux backends, and `xfreerdp3` on `PATH`.

```sh
cargo run
```

## Features & Settings

### Profiles and RDP import

Supports creating and saving connection settings, and importing RDP files.

### Connection settings

The launcher preserves these options from the original alias:

```text
/v:<server>
/u:<DOMAIN\username>
/gateway:g:<gateway>,u:<username>,d:<domain>,type:rpc,p:<gateway-password>
/load-balance-info:tsv://MS Terminal Services Plugin.1.Standard
+clipboard
+dynamic-resolution
/size:100%
/audio-mode:0
```

The remote password is supplied with `/p:`. These lines are **not** shell commands: they are written directly to a pipe, one argument per line. `xfreerdp3` is launched with only `/args-from:stdin` in its argument list. This syntax is documented by the locally installed `xfreerdp3(1)` manual (FreeRDP 3.33.1).

Load-balance information is editable; clearing it omits that option. An empty gateway omits the gateway option entirely. Gateway transport uses RPC. The options above show the Desktop defaults. Choosing explicit scaling adds `/scale-desktop:<percentage>`. Clipboard sharing allows clipboard data to cross between the local and remote machine.

Named profiles, their order, and the active selection are stored in `$XDG_CONFIG_HOME/tin/profiles.conf`, falling back to `$HOME/.config/tin/profiles.conf`. Writes replace the file atomically with owner-only permissions. Creating, importing, renaming, duplicating, deleting, and selecting profiles persist those actions; field edits require **Save profile**. The versioned format preserves spaces and backslashes and contains no password fields. On first use, existing `profile.conf` settings migrate into **Default**; the legacy file is retained, and Default keeps the old keyring namespace.

## License

See [LICENSE](LICENSE) for copyright details.
