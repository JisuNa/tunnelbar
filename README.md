# TunnelBar

A macOS menu bar app for turning `kubectl port-forward` tunnels on and off.

[한국어](README.ko.md)

<img src="screenshots/menu.png" alt="Menu" width="410">

Keeping a terminal tab open for every `kubectl port-forward`, and restarting it whenever it drops, gets old. TunnelBar keeps your tunnels one click away in the menu bar and reconnects them for you. Its only runtime dependency is `kubectl`.

## Features

- Toggle each tunnel from the menu bar; dev and prod tunnels are grouped separately
- The menu bar icon shows the state: off, dev on, or prod on (prod takes priority)
- Automatic reconnect with backoff: 1, 2, 4, 8, 16, then every 30 seconds
- Detects a busy local port and waits instead of failing
- Copy button: the tunnel's URL, or `127.0.0.1:<local port>` when no URL is set
- Add a tunnel by pasting a `kubectl ... port-forward ...` command
- Launch at login
- English or Korean UI (follows the system language by default)

## Requirements

- macOS 14 or later
- [Rust](https://rustup.rs) (edition 2024), to build
- `kubectl` with the contexts you want to use

## Install

There is no prebuilt release. Build and install from source:

```sh
git clone https://github.com/JisuNa/tunnelbar.git
cd tunnelbar
./bundle.sh
```

`bundle.sh` builds a release binary, packs it into `TunnelBar.app`, signs it ad hoc, quits a running TunnelBar, replaces `/Applications/TunnelBar.app`, and launches it.

## Configuration

Open **Settings…** (`⌘,`) from the menu. Add and edit tunnels in the **Tunnels** tab. Pick the UI language (System, Korean, English) in the **General** tab; the change applies immediately.

<img src="screenshots/settings.png" alt="Settings" width="640">

Tunnels are stored in:

```
~/Library/Application Support/TunnelBar/tunnels.json
```

On first launch the file is filled with example tunnels. Replace them with your own.

```json
[
  {
    "name": "Grafana",
    "prod": false,
    "context": "my-dev-cluster",
    "namespace": "monitoring",
    "target": "svc/grafana",
    "local_port": 10000,
    "remote_port": 80,
    "url": "http://localhost:10000"
  }
]
```

| Field | Meaning |
|-------|---------|
| `name` | Label shown in the menu |
| `prod` | `true` puts the tunnel in the prod group |
| `context` | kubeconfig context (`--context`) |
| `namespace` | Namespace (`-n`) |
| `target` | `svc/<name>`, `pod/<name>`, `deploy/<name>`, … A bare name is treated as `pod/<name>` |
| `local_port` / `remote_port` | `<local>:<remote>` |
| `url` | Optional. What the copy button copies |

The paste box understands `--context`, `-n`/`--namespace`, the target, and `<local>:<remote>`. Other flags are skipped. The `:<remote>` form (random local port) is not supported.

## How it works

- Each tunnel runs `kubectl --context <ctx> -n <ns> port-forward <target> <local>:<remote>`.
- macOS apps get a minimal `PATH`, so TunnelBar reads your login shell's `PATH` once (`$SHELL -lic 'echo $PATH'`) to find `kubectl` and its auth plugins.
- A tunnel counts as connected once `kubectl` prints `Forwarding from`. If it exits, TunnelBar shows the last error line and retries with backoff.

## Security

TunnelBar runs `kubectl` with your own kubeconfig credentials. A prod tunnel is a live connection to your production cluster. `kubectl port-forward` listens on `127.0.0.1` by default.

When you report an issue, remove cluster names, ARNs, and other real context values from logs and screenshots.

## Troubleshooting

| Message | Fix |
|---------|-----|
| `Couldn't run kubectl` (`kubectl 실행 실패`) | Make sure `kubectl` is on your login shell's `PATH`, then restart TunnelBar |
| `Port in use` (`포트 사용 중`) | Find the process with `lsof -i :<port>`, or pick another local port |
| `tunnels.json is malformed` (`tunnels.json 형식 오류`) | The broken file was moved to `tunnels.json.bad`. Fix it and move it back |

## Uninstall

1. Turn off **Launch at Login** in the menu, then quit.
2. Delete `/Applications/TunnelBar.app`.
3. Delete `~/Library/Application Support/TunnelBar/`.

## Development

```sh
cargo run       # run without bundling
cargo test      # parser, validation, config, backoff, process supervision
```

To regenerate the app icon after editing `assets/app-icon.svg`:

```sh
swift assets/svg2png.swift assets/app-icon.svg icon.png 1024
```

Then build `AppIcon.icns` from `icon.png` with `iconutil`.

## License

[MIT](LICENSE)
