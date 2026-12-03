# router-map

Static OSPF topology map generator for MikroTik RouterOS v7.

Polls one or more routers over the RouterOS API, collects OSPFv2/OSPFv3
neighbours, merges them with manually placed devices, and writes a small static
site. Router-LSAs are decoded as well, so a single router can expose the whole
area, not just its direct neighbours.

- `index.html` + `data.json` — interactive map
- `changes.html` + `changes.json` — bounded change history
- `assets/` — shared JS/CSS, icons and background images

The pages fetch their JSON at runtime; the HTML is a static shell.

## Build

```bash
cargo build --release
cargo test
```

Rust 1.88 or newer, edition 2024.

## Run

```bash
router-map --config config.toml
router-map --config config.toml --watch 300
router-map --config config.toml --no-changes
```

| Flag | Environment | Default |
|---|---|---|
| `--config` | `ROUTER_MAP_CONFIG` | `config.toml` |
| `--output` | `ROUTER_MAP_OUTPUT` | `[global].output` |
| `--changes-output` | `ROUTER_MAP_CHANGES_OUTPUT` | same as output |
| `--watch [SECS]` | — | one-shot; `[global].watch` when omitted |
| `--no-changes` | — | changes enabled |

Exit codes: `0` success (including partial polls), `1` config error, `2` output
write error, `3` all routers failed. On total failure the previous output is left
untouched.

## Config

See `config.example.toml`. Minimum router:

```toml
[[router]]
name = "rb5009"
host = "rb5009.example.net"
user = "service"
password = "secret"
```

Static, non-pollable devices use `[[device]]` with `position` and optional
`addresses`. Positions are pixels from the canvas centre (`+x` right, `+y` down).
Discovered peers without config are reverse-DNS named, hashed (`auto:<fnv1a64>`)
and auto-placed with a warning.

`changes_output` defaults to `output`. When they are equal, `index.html` links to
`changes.html` and highlights the latest changes. When they differ, the two sites
are independent: the map has no Changes link/highlight, and `changes.html` shows a
Map link only when `map_url` is set.

Change history is limited by `history_runs` (default 200).

## Redaction

`redact = ["address", "sysinfo"]` is the default. Supported keys:

- `address` — host, addresses, ports, neighbour addresses
- `sysinfo` — model, RouterOS version, uptime, board
- `tags` — tag names (tag chips are disabled in the page)
- `ospf` — router-id, instance/area/neighbour details

Redaction is applied to both `data.json` and `changes.json`. Positions are never
redacted because the map needs them. Names remain visible.

## Security

- Prefer `transport = "tls"` (API-SSL) or a trusted management network. Plain API
  8728 sends credentials unencrypted.
- API-SSL requires a certificate configured on the router; `insecure = true` only
  skips verification, it does not create a certificate.
- Keep `config.toml` private; it is gitignored. The process warns when it is
  group/other-readable.

## Container

```bash
podman pull ghcr.io/pdostal/router-map:latest

podman run --rm \
  --read-only \
  --cap-drop=all \
  --security-opt no-new-privileges \
  -v "$PWD/config.toml:/config/config.toml:ro,Z" \
  -v "$PWD/map.svg:/config/map.svg:ro,Z" \
  -v "$PWD/icons:/config/icons:ro,Z" \
  -v "$PWD/out:/out:Z" \
  ghcr.io/pdostal/router-map:latest \
  --output /out --changes-output /out --watch
```

Split output:

```bash
podman run --rm \
  --read-only \
  --cap-drop=all \
  --security-opt no-new-privileges \
  -v "$PWD/config.toml:/config/config.toml:ro,Z" \
  -v "$PWD/map.svg:/config/map.svg:ro,Z" \
  -v "$PWD/icons:/config/icons:ro,Z" \
  -v "$PWD/out:/out:Z" \
  -v "$PWD/changes:/changes:Z" \
  ghcr.io/pdostal/router-map:latest \
  --output /out --changes-output /changes --watch
```

`/out` and `/changes` must be writable by UID 65532.

Logs go to stdout/stderr at `info` level by default. View them with
`podman logs -f router-map`; override with `-e RUST_LOG=debug` or the Quadlet
`Environment=RUST_LOG=debug`.

Build locally with `podman build -t router-map .` instead of pulling.

## Deployment

`compose.yaml` runs the watch loop with `podman-compose up -d` (or
`podman compose up -d`). `packaging/router-map.service` is a native systemd unit.

### systemd Quadlet

Rootless example:

```bash
mkdir -p ~/.config/containers/systemd ~/router-map/config ~/router-map/out
cp packaging/router-map.container ~/.config/containers/systemd/
cp config.toml map.svg ~/router-map/config/
cp -r icons ~/router-map/config/
systemctl --user daemon-reload
systemctl --user start router-map.service
loginctl enable-linger "$USER"
systemctl --user enable --now podman-auto-update.timer
```

The container unit is `packaging/router-map.container`; edit the `Volume=` paths
for rootful use (`/etc/containers/systemd/` and `/srv/router-map`).
`podman auto-update` is enabled by `AutoUpdate=registry`.

Serve the output directory with any web server; send
`Cache-Control: no-cache` for `data.json` and `changes.json`.

## License

GPL-3.0-only. The `mikrotik_api` client is GPL-3.0.
