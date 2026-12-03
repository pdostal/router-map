# router-map — implementation plan (v3)

Rust CLI that polls MikroTik RouterOS v7 routers, collects OSPFv2/OSPFv3 topology,
merges it with statically configured devices, writes a static HTML map shell plus a
runtime-loaded `data.json`, and keeps a bounded change history in `changes.json`
rendered by `changes.html`.

## 0. Live probe findings (read-only, rb5009.tata)

- RouterOS 7.25.2, RB5009UPr+S+, arm64. Plain API 8728 works.
- API-SSL 8729 is enabled but has `certificate=none`; TLS handshake fails. `insecure`
  cannot fix a missing server certificate — the router needs a cert configured.
- Three OSPF instances: `ngn-v2` (version 2), `ngn-v3` (version 3, IPv6),
  `pdostal-v4` (disabled). OSPFv3 is real and must be modelled.
- `/routing/ospf/network/print` does **not exist** (`no such command prefix`).
- `/routing/ospf/lsa/print` works with
  `.proplist=instance,area,type,id,originator`; requesting `body` hangs. LSA `id`
  has no prefix length. Types seen: `external`, `router`, `network`,
  `intra-area-prefix`, `link`.
- `/routing/ospf/neighbor/print` keys: `instance, area, interface, address,
  router-id, state, state-changes, adjacency, timeout, dynamic`. `adjacency` is a
  duration string, not uptime. Addresses are plain IPv4/IPv6.
- `/routing/ospf/interface/print` has `instance-id` (always 0 here), `area`, `cost`,
  `state`, `type`, `address` (v2 carries `%iface`). Resolve instance through
  `/routing/ospf/area` (`area` name → `instance`).
- `/routing/route` has no useful OSPF routes (one, distance 110); `/ip/route` none.
  Do not use route tables for advertised networks.
- `/ip/address/print` gives accurate interface CIDRs
  (`address=172.25.25.32/31`, `interface=wg-pot`).

## 1. Decisions

| Area | Decision |
|---|---|
| Repo | `pdostal/router-map`, default branch **`master`**, remote set, no commits |
| Deliverable | Binary only (`router-map`), no public library API |
| Rust | Edition 2024, latest stable, MSRV 1.88 |
| RouterOS client | `mikrotik_api` 0.5 (tokio, TLS, generic calls, insecure option) |
| License | **GPL-3.0-only** — `mikrotik_api` is GPL-3.0 |
| Transport | Plain 8728 and API-SSL 8729 per router; `insecure` opt-in |
| RouterOS version | v7 only |
| Run modes | One-shot default; `--watch [SECS]` loop, default 300 s; config loaded once |
| OSPF scope | OSPFv2 + OSPFv3, all enabled instances unless filtered |
| Instance filter | `versions = [2, 3]` (stable), optional `instances = ["ngn-v2"]` allowlist |
| Topology truth | Neighbor + interface tables; LSA summarized, never `body` |
| Peer matching | router-id, neighbor address, config `host`/`addresses`, DNS both ways |
| Both directions | One link per pair+area+instance+version; both costs in label/tooltip |
| Positions | Pixels from canvas center, `position = [x, y]`, +x right, +y down |
| Canvas | Background image native size; `canvas = [w, h]` when no background |
| Background | `background_light` / `background_dark`; `veil_light` / `veil_dark`; formats PNG/JPEG/WebP/SVG |
| Unknown peers | Reverse-DNS name (fallback IP), stable hash id, auto-place + warn |
| Static devices | No manual links; linked when discovered topology names them |
| Icons | Explicit `icon`; `icon_size` global/per-device; SVG/PNG/JPEG/WebP; warn + fallback |
| Frontend | Vanilla JS + inline SVG, no CDN, no build step; modern evergreen browsers |
| Dynamic data | Static shells fetch JSON from their own directory; no cross-directory fetch |
| Change history | Read `<output>/data.json`, append to `<changes_output>/changes.json`, `history_runs` limit |
| Diff basis | Redacted JSON (no private raw history) |
| Map highlight | Same-directory only; latest run pulse/badge + toggle; ghosts for removals |
| Changes page | Full independent site; flat table, filters; focus map only when same dir |
| Split mode | Map has no Changes link/highlight; changes page links back only via `map_url` |
| Changes toggle | `changes = false` or `--no-changes` stops generation, leaves existing files |
| All routers fail | Keep previous outputs untouched; exit 3 once, keep waiting in watch |
| Watch errors | Write failure logs and retries next tick; config changes need a restart |
| Tooltips | Hover follows cursor, tap opens, click pins, Esc closes |
| Filtering | Text search (name/desc/tags/address/area) + tag chips (AND); dim non-matches |
| Area display | Tooltip only; instance/version also in tooltip |
| Link style | Width + old cost palette (red/green/teal/blue/purple); `10/20` labels; toggle |
| Output | Fixed names: `output` site and `changes_output` site |
| Config | `[[router]]` + `[[device]]`, TOML, `config.toml` gitignored |
| Secrets | Password only in gitignored `config.toml`; no env/file override |
| Redaction | Supported: `address`, `sysinfo`, `tags`, `ospf`; defaults `address`, `sysinfo` |
| Container | Multi-arch `ghcr.io/pdostal/router-map`, static musl + distroless |
| CI | fmt, clippy, tests, cargo-deny, cargo-audit, musl build, multi-arch image |
| Releases | SemVer `vX.Y.Z`; tarballs + sums; SPDX SBOM + provenance |
| Image tags | `master` → `latest` + `sha-…`; tags → `X.Y.Z`, `X.Y` |
| systemd | Loop-mode service only (`--watch`), no timer |
| Compose | Watch service, `restart: unless-stopped` |
| Docs | English README; new favicon; basic print stylesheet |

## 2. Repo state and first steps

- `.git` exists, `origin` = `git@github.com:pdostal/router-map.git`, no commits.
- `config.toml` is untracked, holds a real password, and is currently not valid TOML
  (unquoted values). It will be rewritten to the new schema.
- First commit adds `.gitignore` **before** staging:
  ```
  /target
  /out
  /config.toml
  *.log
  .DS_Store
  ```
- Commit `config.example.toml` with placeholders only.
- Rewrite `config.toml` with a script that reads the password and writes it back,
  never printing it.
- CI triggers on `master`, PRs, and `v*` tags.

## 3. Config schema

```toml
[global]
title = "NGN OSPF map"
background_light = "map-light.png"   # optional, relative to config file
background_dark  = "map-dark.png"    # optional; same dimensions as light
veil_light = 0.10                    # 0.0–1.0 overlay opacity
veil_dark  = 0.30
canvas = [1600, 1000]                # used when no background
output = "out"                       # map site: index.html, data.json, assets
changes_output = "out"               # changes site; default = output
changes = true                       # false / --no-changes: no changes files
map_url = ""                         # optional back-link from changes.html when split
watch = 300
timeout = 10                         # seconds per API call
total_timeout = 30                   # seconds per router
retries = 0
resolve = true                       # forward + reverse DNS
link_cost_breaks = [10, 20, 45, 60, 100]
history_runs = 200                   # changes.json retention
redact = ["address", "sysinfo"]      # address, sysinfo, tags, ospf

[[router]]
name = "rb5009.tata"                 # stable unique node id
type = "routeros"                    # reserved for future sources
host = "rb5009.tata.pdostal.net"
port = 8728                          # default 8729 for tls, 8728 for plain
transport = "plain"                  # "plain" | "tls"
insecure = false                     # tls only; bypass cert verification
user = "service"
password = "<set-in-local-config>"   # gitignored config only
addresses = ["192.0.2.1"]            # extra match keys (IPs)
router_id = "192.0.2.1"              # optional explicit OSPF router-id
versions = [2, 3]                    # OSPF versions; default all
instances = []                       # optional instance-name allowlist
desc = "RB5009 test switch + VPN concentrator"
tags = ["pdostal", "mikrotik"]
icon = "icons/mikrotik.svg"
icon_size = 32
position = [0, 0]

[[device]]
name = "some-switch"
desc = "Not polled, placed manually"
tags = ["switch"]
icon = "icons/switch.svg"
icon_size = 32
position = [-120, 80]
addresses = ["192.0.2.50"]
```

Rules:

- `name` unique across routers and devices; duplicate = fatal config error.
- `router` requires `host`, `user`, `password`; `port` defaults by transport.
- `versions` and `instances` both filter; both empty = all enabled instances.
- `position` missing on a router or device → auto-place + warning.
- `icon` missing/unreadable → warning + generic `router.svg`/`device.svg`.
  Accepted formats: SVG, PNG, JPEG, WebP.
- Background formats: PNG, JPEG, WebP, SVG. Light and dark must have identical
  dimensions when both are set; mismatch warns and uses light dimensions. If only
  `background_light` is set, it is reused for the dark theme.
- `history_runs` must be 1–10000; default 200.
- `redact` validated against `address`, `sysinfo`, `tags`, `ospf`; `position` is not
  redactable because the map needs exact offsets.
- Unknown TOML keys are errors (`deny_unknown_fields`).
- Paths in config resolve relative to the config file; absolute paths used as-is.
- `output` and `changes_output` directories are created if missing.
- `changes_output` defaults to `output`; when it differs, both sites are independent
  (their own HTML, JSON and asset copies) and neither page fetches across directories.
- `changes = false` (or `--no-changes`) skips diff/history and leaves existing
  `changes.html`/`changes.json` untouched.
- `map_url` is only used by `changes.html` when the directories differ; same-directory
  pages link to each other automatically.
- Warn if `config.toml` is group/other-readable (Unix mode).

## 4. Data model

```rust
struct Node {
    id: String,                 // config name or "auto:<fnv1a64>"
    name: String,               // config name or reverse-DNS/IP
    kind: NodeKind,             // Router | StaticDevice | Discovered
    desc: Option<String>,
    tags: Vec<String>,
    icon: IconRef,
    icon_size: u32,
    position: Option<(f64, f64)>,
    auto_placed: bool,
    addresses: Vec<String>,
    router_id: Option<String>,
    transport: Option<Transport>,
    status: Status,             // Ok | Unreachable(String) | Static
    sys: Option<SysInfo>,
    ospf: OspfInfo,
}

struct OspfInfo {
    instances: Vec<InstanceInfo>,   // name, version, vrf, router_id
    areas: Vec<AreaInfo>,           // name, area_id, type, instance
    neighbors: Vec<NeighborInfo>,   // instance, area, iface, address, state, adjacency
    local_networks: Vec<String>,    // CIDRs from /ip/address on OSPF interfaces
    external_ids: Vec<String>,      // LSA external ids; mask unknown
    lsa_counts: BTreeMap<String, usize>,
}

struct Link {
    a: String,                  // lexical order, a < b
    b: String,
    area: String,               // area name
    area_id: String,            // e.g. 0.0.0.0
    instance: String,
    version: u8,                // 2 or 3
    directions: Vec<Directional>,
}

struct Directional {
    from: String,
    to_addr: String,
    iface: Option<String>,
    cost: Option<u32>,
    state: String,
    adjacency: Option<String>,  // duration string, display only
    last_seen: String,
}
```

Link keys include `area`, `instance`, and `version` so OSPFv2 and OSPFv3
adjacencies between the same routers stay separate.

`data.json`:

```json
{
  "version": 1,
  "generated_at": "2026-12-03T10:00:00Z",
  "title": "NGN OSPF map",
  "canvas": [1600, 1000],
  "background_light": "assets/background-light.png",
  "background_dark": null,
  "veil_light": 0.10,
  "veil_dark": 0.30,
  "link_cost_breaks": [10, 20, 45, 60, 100],
  "redact": ["address", "sysinfo"],
  "nodes": [],
  "links": [],
  "warnings": []
}
```

## 5. RouterOS collection

One connection per router, sequential calls, `timeout` per call, `total_timeout`
per router, `retries` per call. All commands read-only.

| Call | Required | Used for |
|---|---|---|
| `/system/identity/print` | yes | identity name |
| `/system/resource/print` | no | model, version, uptime |
| `/system/routerboard/print` | no | board/serial (warn on CHR) |
| `/routing/ospf/instance/print` | yes | instance name, version, router-id, vrf, disabled |
| `/routing/ospf/area/print` | yes | area name/id/type → instance mapping |
| `/routing/ospf/interface/print` | yes | iface, area, cost, state, type |
| `/routing/ospf/neighbor/print` | yes | adjacency: address, router-id, area, state |
| `/ip/address/print` | yes | local CIDRs for OSPF interfaces |
| `/routing/ospf/lsa/print` | no | counts by type + external ids |

Implementation notes:

- `mikrotik_api::generic_array_call::<T>` with `#[serde(default)]` structs; keys with
  `-`/`.` use explicit `#[serde(rename)]`.
- Always use `.proplist` on LSA:
  `=.proplist=instance,area,type,id,originator`. Never request `body`; it hangs the
  live router.
- Skip disabled instances. Resolve each interface's instance through the area table:
  `interface.area` → `area.name` → `area.instance`. Do not trust `instance-id`.
- `neighbor.adjacency` is a duration string; show it as “adjacent for …”, never diff it.
- `neighbor.address` is a plain IP; strip `%iface` from `/ip/address` values.
- Local networks: for each OSPF interface, collect `/ip/address` entries whose
  `interface` matches; store the CIDR (`address` field).
- External networks: LSA rows with `type` in `external` (and `summary`/`nssa` if
  present); `id` is a prefix without mask → label “network, mask unknown”.
- Optional tables that error log a warning and yield empty; neighbor/interface/
  instance failure marks the router unreachable.
- Passwords never appear in logs, errors, JSON, or HTML.
- API-SSL requires a configured certificate on the router; `insecure` only skips
  verification, it cannot fix `certificate=none`.

## 6. DNS, matching, merging

- Build a match map from `host`, `addresses`, `router_id`, and forward-resolved
  config hosts.
- DNS: `dns-lookup` (system resolver), 2 s timeout, cached per run.
  - Forward-resolve every config `host` (and `addresses` if hostnames).
  - Reverse-resolve auto peer IPs for display names; fall back to the IP.
- Resolve each neighbor by router-id first, then address.
- Unmatched → node id `auto:<fnv1a64 hex>` (stable across DNS changes), display
  reverse-DNS or IP, auto-place, warn.
- Link key = unordered pair + area + instance + version. Add one `Directional` per
  direction; one-way observations are labelled in the tooltip.
- Unreachable routers keep configured positions and links observed by peers.
- Static devices appear even with no discovered links.
- Normalize IPs: trim, lowercase IPv6, strip `%iface`.

## 7. Layout and rendering

- `svg_x = canvas_w / 2 + position.x`, `svg_y = canvas_h / 2 + position.y`.
- Background: two `<image>` elements (light/dark) at native size, toggled by
  `prefers-color-scheme`; veil `<rect>` uses `veil_light`/`veil_dark`.
- No background → quiet grid on `canvas`.
- Auto-placement: deterministic golden-angle spiral around center; skip positions
  colliding with configured nodes (radius check). No runtime force layout.
- Initial view: scale to cover viewport width (`max(1, viewport_w / canvas_w)`),
  center; drag pans, wheel zooms, double-click resets.
- Links: straight lines; parallel links between the same pair are offset
  perpendicularly. Solid when both directions Full; dashed when one-way or non-Full.
  Width 1–5 px by `link_cost_breaks`; old cost palette (red/green/teal/blue/purple).
- Link label: `10/20` (lexical node order), or `10` when both directions match.
  Hidden until the cost-label toggle is on.
- Nodes: 32 px (or `icon_size`) `<img>`, label below, status ring:
  ok / unreachable (grey) / static (dashed) / discovered (accent).
- Labels always visible; hide lower-priority labels on collision and for auto nodes
  below a zoom threshold.
- Header: title, generated timestamp (local display of UTC value), counts, search,
  tag chips, cost toggle, discovered-nodes toggle, changes toggle, warnings badge
  (`! N`, hover lists warnings), nav links `Map | Changes` only when both pages share
  a directory and `changes = true`. Changes toggle only when the map can load
  `changes.json`; split mode hides link and highlight entirely.
- Tooltips: hover follows cursor; tap opens; click pins; Esc closes. Device fields:
  name, desc, tags, address+transport (`address` redaction), instance/version/areas,
  neighbor states, `adjacency`, local CIDRs, external LSA ids, model/version/uptime
  (`sysinfo` redaction), link summary, status/error.
- Link tooltip: endpoints, area name/id, instance, version, per direction
  cost/iface/state/adjacency/neighbor address (`address` redaction), last seen,
  one-way warning.
- Filtering dims non-matching nodes and links touching them. Search matches name,
  description, tags, addresses/hostnames, area and instance names. Tag chips are AND;
  if `tags` is redacted, chips are disabled (tags remain internal).
- All user text via `textContent`; never `innerHTML`.
- Accessibility: nodes focusable, Enter pins, Esc closes, `role="dialog"` tooltips,
  icon `alt`, reduced-motion respected.
- Print CSS: white background, hide controls/tooltips, keep labels and cost labels.

## 8. Change tracking

Each run, unless changes are disabled:

1. Read the existing `<output>/data.json` if present and `version == 1`; otherwise
   start a baseline run with a warning.
2. Compute a diff between the previous redacted `data.json` and the new redacted
   JSON in memory.
3. Append the run to `<changes_output>/changes.json`, keep the newest
   `history_runs` (default 200), write `<output>/data.json` and
   `<changes_output>/changes.json`, then copy the HTML shells/assets into both
   configured directories.
4. If `changes.json` is missing/corrupt, start a fresh history with the current run
   and log a warning; do not fail generation.
5. If `changes_output` differs from `output`, write a full independent changes site
   there (`changes.html`, `changes.json`, own assets). The map page does not fetch
   across directories.

`changes = false` or `--no-changes` skips this whole section: no read, no diff, no
history write, and existing changes files are left untouched.

### Same directory vs split

- Same directory (`changes_output` omitted or equal to `output`): one site with
  `index.html`, `changes.html`, both JSON files and one shared asset set. Both pages
  link to each other. The map fetches `changes.json`, highlights the latest run, and
  supports `#focus=...` links from the changes table.
- Split directories: two independent sites. The map has no Changes link and no
  highlight/ghosts. `changes.html` is standalone; if `map_url` is set it renders a
  “Map” link back, but object rows cannot focus the map and render as plain text.
- A changes directory without an existing `changes.json` starts a new baseline; old
  history is not searched or migrated.

### Diff rules

- Node identity: `id`. Detect `node_added`, `node_removed`.
- Link identity: `(min(a,b), max(a,b), area, area_id, instance, version)`.
  Detect `link_added`, `link_removed`.
- Direction identity: `from`. Detect `direction_added`, `direction_removed`.
- `reachability_changed`: node status Ok ↔ Unreachable (Static is not diffed).
- `neighbor_state_changed`: per-direction `state` (Full, Down, …).
- `cost_changed`: per-direction `cost`.
- `metadata_changed`: `desc`, `tags`, `icon`, `icon_size`, `position`, `kind`.
- `display_name_changed`: node `name` (reverse DNS or config rename).
- `instance_area_changed`: node instance/area sets, or a link’s area/instance.
- `local_network_added` / `local_network_removed`: node `local_networks` set.
- `external_network_added` / `external_network_removed`: node `external_ids` set.
- Ignore: `last_seen`, `adjacency` duration, LSA counts, timestamps, warnings,
  generated counts.
- Every event gets `id = "<run-id>:<seq>"` (seq starts at 1), stable for
  notification-tooling dedupe.
- Redaction is applied before diffing, so redacted fields produce no noise.
- Partial runs: if any router failed, set `partial: true` and `failed_routers`, and
  suppress all removals, `direction_removed`, `reachability_changed` (to
  unreachable), and `neighbor_state_changed` (to non-Full) for that run. Still
  record additions/updates. This avoids a failed poll looking like a mass outage.
- All routers fail: do not write `data.json` or `changes.json`; log the failure and
  keep the previous outputs. One-shot exits 3; watch mode keeps waiting for the next
  tick.

### `changes.json` (version 1)

```json
{
  "version": 1,
  "generated_at": "2026-12-03T10:00:00Z",
  "runs": [
    {
      "id": "2026-12-03T10:00:00Z",
      "at": "2026-12-03T10:00:00Z",
      "baseline": false,
      "partial": false,
      "failed_routers": [],
      "counts": { "added": 1, "removed": 0, "changed": 3 },
      "warnings": [],
      "changes": [
        { "id": "2026-12-03T10:00:00Z:1", "type": "node_added",
          "node": "auto:9f2c41d7b8a03e51", "name": "peer.example",
          "context": { "position": [10, 20], "icon": "assets/icons/router.svg" } },
        { "id": "2026-12-03T10:00:00Z:2", "type": "link_added",
          "a": "rb5009.tata", "b": "auto:9f2c41d7b8a03e51",
          "area": "ngn", "area_id": "0.0.0.0", "instance": "ngn-v2", "version": 2 },
        { "id": "2026-12-03T10:00:00Z:3", "type": "neighbor_state_changed",
          "a": "rb5009.tata", "b": "auto:9f2c41d7b8a03e51",
          "from": "rb5009.tata", "old": "Full", "new": "Down",
          "area": "ngn", "instance": "ngn-v2", "version": 2 },
        { "id": "2026-12-03T10:00:00Z:4", "type": "cost_changed",
          "a": "rb5009.tata", "b": "auto:9f2c41d7b8a03e51",
          "from": "rb5009.tata", "old": 10, "new": 20,
          "area": "ngn", "instance": "ngn-v2", "version": 2 },
        { "id": "2026-12-03T10:00:00Z:5", "type": "local_network_added",
          "node": "rb5009.tata", "value": "192.0.2.0/24" },
        { "id": "2026-12-03T10:00:00Z:6", "type": "node_removed",
          "node": "auto:9f2c41d7b8a03e51", "name": "peer.example",
          "context": { "position": [10, 20], "icon": "assets/icons/router.svg" } }
      ]
    }
  ]
}
```

- `runs` is append-only order (oldest → newest), bounded to `history_runs`
  (default 200).
- Run `id` is the RFC3339 UTC generation time; if a duplicate exists, append `-2`,
  `-3`, … . Event ids are `<run-id>:<seq>`, starting at 1.
- Change events are self-contained enough for future notification tooling:
  stable `type`, node/link identifiers, `old`/`new`, area/instance/version, and
  `context` for removed/added ghosts.
- `context` for removed nodes carries last known name, position, icon, kind; for
  removed links carries endpoint names/positions so the map can draw ghosts.

### `changes.html`

- Static shell, fetches its local `changes.json`, flat table newest run first.
- Columns: time, run, type, object, change, area/instance.
- Run separator rows with timestamp, counts, `partial`/`baseline` markers.
- Filters: type checkboxes + text search; “changed only” not needed.
- Same-directory mode: clicking an object opens
  `index.html#focus=node:<id>` or `index.html#focus=link:<a>|<b>|<area>|<version>`,
  where the map centres and pulses that item.
- Same-directory mode: `index.html` also fetches `changes.json`; latest run only
  (unless baseline) pulses changed nodes/links, shows a changes toggle in the header,
  and draws ghosts for removed nodes/links.
- Split mode: object rows are plain text; `changes.html` shows a “Map” nav link only
  when `map_url` is configured; the map page has no Changes link.
- Removed ghosts: dashed outline, struck-through label, no tooltip metrics; only
  latest run, hidden when the changes toggle is off.

## 9. Dynamic data and redaction

- `index.html` and `changes.html` are static shells copied from `web/`; each fetches
  the JSON in its own directory at runtime. No embedded graph, no cache-busting query.
  Document that the web server should send `Cache-Control: no-cache` for both.
- `data.json` lives in `output`; `changes.json` lives in `changes_output`. When the
  directories differ, nothing is fetched across them and the map has no change
  highlight.
- Title, counts, backgrounds, veils, costs and warnings live in `data.json`; history
  lives in `changes.json`. HTML carries no data of its own.
- Redaction applies once to both JSON files:
  - `address` — `host`, `addresses`, neighbor addresses, port/transport details.
  - `sysinfo` — model, version, uptime, board/serial.
  - `tags` — tag names; page disables tag chips.
  - `ospf` — router-id, instance/area/neighbor details.
- Defaults: `["address", "sysinfo"]`. `position` is never redactable.
- History already written keeps its old redaction; new runs use current rules.
- HTML and JSON cannot diverge because HTML has no data of its own.

## 10. CLI, pipeline, outputs

```
router-map [--config PATH] [--output DIR] [--changes-output DIR] [--no-changes]
           [--watch [SECS]] [--log-level LEVEL]
```

- Config: `--config` > `ROUTER_MAP_CONFIG` > `./config.toml`.
- Map output: `--output` > `ROUTER_MAP_OUTPUT` > `[global].output` > `./out`.
- Changes output: `--changes-output` > `ROUTER_MAP_CHANGES_OUTPUT` >
  `[global].changes_output` > same as map output.
- `--no-changes` overrides `changes = true` for this run.
- `--watch` without value uses `[global].watch` (default 300 s). Config is loaded
  once; restart the process to apply config changes.
- Pipeline: load → validate → resolve paths/DNS → poll concurrently → merge →
  redact → if changes enabled: read previous, diff, append history → write JSON +
  copy shells/assets to both directories → log summary.
- If every router fails: log, leave both output directories untouched; one-shot
  exits 3, watch sleeps and retries next tick.
- Watch: skip a tick if the previous run is still active; a write error logs and
  retries next tick; SIGINT/SIGTERM stops cleanly after the current write.
- Partial success: failed routers render unreachable; everything else still renders.
- Output in `output`:
  - `index.html` — map shell.
  - `data.json` — redacted current graph.
  - `assets/` — common.js, map.js, style.css, icons, backgrounds, favicon.svg.
- Output in `changes_output`:
  - `changes.html` — changes shell.
  - `changes.json` — redacted change history (≤ `history_runs`).
  - `assets/` — common.js, changes.js, style.css, favicon.svg (independent site).
- When both paths are equal, assets are copied once and both pages link to each
  other. When they differ, each site gets its own full asset copy.
- Web shell files embedded with `include_str!`/`include_bytes!`; only user
  icons/backgrounds read from disk.
- Writes atomic per file (`*.tmp` + rename); assets overwritten only when changed.
- Exit codes: 0 success (incl. partial), 1 config/validation, 2 output write,
  3 all routers failed (previous outputs untouched).

## 11. Project layout

```
Cargo.toml
src/main.rs            cli, watch loop, exit codes
src/config.rs          TOML structs, defaults, validation
src/model.rs           Node/Link/Directional/Status/SysInfo/OspfInfo
src/source/mod.rs      source abstraction (future BIRD/other vendors)
src/source/routeros.rs connect, auth, table fetches, typed rows
src/dns.rs             forward/reverse lookup cache, timeouts
src/merge.rs           matching, link keying, dedup, auto-placement
src/changes.rs         diff engine, history retention, changes.json
src/render.rs          data.json/changes.json writing, redaction
src/assets.rs          icon/background copying, embedded web files
web/index.html         map shell, nav
web/changes.html       changes shell, nav
web/common.js          fetch helpers, shared UI
web/map.js             SVG map, zoom/pan, tooltips, filters, highlights
web/changes.js         table, filters, run grouping
web/style.css
web/favicon.svg
web/icons/router.svg
web/icons/device.svg
config.example.toml
Dockerfile
compose.yaml
packaging/router-map.service
.github/workflows/ci.yml
.github/workflows/release.yml
README.md
LICENSE                GPL-3.0
```

Dependencies: `tokio`, `mikrotik_api` (tls), `serde`/`serde_json`, `toml`, `clap`
(derive + env), `tracing`/`tracing-subscriber` (env-filter), `anyhow`, `time`,
`dns-lookup`.

## 12. CI, container, releases

`ci.yml` on push to `master` and PRs:

1. `cargo fmt --check`
2. `cargo clippy --all-targets -- -D warnings`
3. `cargo test`
4. `cargo deny check` (licenses allow GPL-3.0, advisories, duplicates)
5. `cargo audit`
6. `cargo build --release` (x86_64-unknown-linux-musl)
7. Docker build check (amd64, no push)

`release.yml` on tag `v*`:

1. Verify tag equals `Cargo.toml` version.
2. Build static musl tarballs for `x86_64` and `aarch64`; attach
   `router-map-<arch>-linux-musl.tar.gz` + `SHA256SUMS`.
3. Build and push multi-arch image to `ghcr.io/pdostal/router-map`:
   - `master` → `latest`, `sha-…`
   - tag → `X.Y.Z`, `X.Y`
4. Generate SPDX SBOM (Syft) and attach it; enable BuildKit provenance.
5. Create the GitHub release.

Dockerfile: multi-stage `rust:1.100-alpine` (musl) → `gcr.io/distroless/static-debian12:nonroot`.
Entrypoint `router-map`; defaults `--config /config/config.toml --output /out`.
Mounts: `-v ./config:/config:ro -v ./out:/out`; `/out` must be writable by UID 65532.
Split mode: add `-v ./changes:/changes` and `--changes-output /changes`; both output
directories must be writable by UID 65532.

Deployment docs: README (config reference, CLI, redaction, TLS warning, no-cache for
JSON, split vs same-directory behaviour), compose watch service, systemd loop-mode
service (`ExecStart=router-map --config … --output /var/www --changes-output
/srv/router_map --watch 300`, `Restart=always`). No timer, no web server config.

## 13. Testing

- Config: valid example, defaults, duplicate names, unknown keys, bad redaction,
  path resolution, background dimension mismatch, `versions`/`instances` filters,
  `output`/`changes_output` defaults and relative resolution, `changes = false`,
  `history_runs` bounds, `map_url` handling.
- Matching: router-id vs address vs host vs DNS, IPv6 normalization, unmatched peer,
  duplicate/one-way observations, `%iface` stripping, stable hash id across DNS
  changes and runs.
- Merge: per-area/per-instance/per-version link keys, parallel links, non-Full state.
- Layout: center-origin math, deterministic auto-placement, collision skip, label
  collision hiding.
- Diff: node/link/direction add/remove, reachability, neighbor state, cost,
  metadata, instance/area, display name, local/external network add/remove;
  event ids; partial-run suppression; `history_runs` bound; baseline on
  missing/corrupt previous data; duplicate run id suffix; new baseline when
  `changes_output` changes.
- Output dirs: same-directory link/highlight/focus, split-directory independent
  sites, no cross-fetch, `map_url` nav, `--no-changes` leaves old files, asset copies
  in both directories, all-routers-fail leaves files untouched, watch write retry.
- Redaction: each key; `data.json` and `changes.json` consistency.
- Render: JSON escaping, cost mapping, old palette classes, `10` vs `10/20` label
  rule, veil selection, light-background reuse in dark mode, icon fallback, tag
  AND filtering, search fields, ghost context, focus hash parsing, print CSS.
- Assets: icon copy/sanitise, background copy, unchanged-file skip, favicon.
- DNS: forward/reverse cache, timeout fallback, `resolve = false`.
- Watch: config loaded once, no implicit reload.
- CLI smoke: `--help`, missing/bad config exit codes, env fallback.
- Fixtures: recorded RouterOS v7 responses (identity, resource, instance, area,
  interface, neighbor, ip address, LSA proplist) plus previous/current data pairs.
- No live-router tests in CI; an `#[ignore]` live test may use env credentials.
- `cargo test` must pass offline.

## 14. Milestones

1. **Scaffold** — Cargo project, CLI, logging, `.gitignore`, GPL-3.0, example config,
   CI fmt/clippy/test/deny/audit green; `config.toml` never staged.
2. **Config + model** — schema, validation, filters, redaction keys, unit tests.
3. **RouterOS source** — plain/TLS, insecure flag, all tables with `.proplist`,
   OSPFv2/v3 instances, typed rows, fixture tests, per-router errors.
4. **DNS + merge** — forward/reverse cache, matching, dedup, one-way detection,
   deterministic auto-placement, warnings.
5. **Change tracking** — diff engine, `changes.json`, `history_runs` bound,
   network diffs, event ids, partial suppression, baseline handling,
   `changes = false`/`--no-changes`, split output directory, unit/fixture tests.
6. **Renderer** — map + changes shells, same-directory links/highlights/focus, split
   sites with optional `map_url`, backgrounds/veils, icons, zoom/pan, tooltips,
   AND tag filters, broad search, label collision hiding, old cost palette, print
   CSS, pulses/ghosts, redaction, atomic writes.
7. **Packaging** — Dockerfile, compose, systemd service, README, release workflow,
   SBOM/provenance, first `v0.1.0` tag and GHCR image.

Acceptance for v0.1.0: existing rb5009 config produces `index.html`, `data.json`,
`changes.html`, `changes.json` with OSPFv2/v3 neighbors, icons, light/dark
backgrounds, tooltips, search, AND tag chips, cost toggle; second run records changes
and highlights them; same-directory and split (`output` vs `changes_output`) modes both
work; `--no-changes` leaves existing changes files untouched; all-router failure keeps
previous outputs; container runs with read-only config and writable output(s); CI green
on `master`; release published.

## 15. Non-goals (v1)

- RouterOS v6, BIRD or other vendors.
- Manual `[[link]]` entries and topology editing.
- HTTP server, live updates, websockets, viewer auth.
- Persisting auto-placed positions back to config.
- Historical data beyond `changes.json`, metrics, alerting, notification delivery.
- LSA body decoding / exact external prefix masks.

Future work: `src/source/` extension point for BIRD and other vendors; `type` in the
router schema selects the source; notification tooling consumes `changes.json`.

## 16. Risks / notes

- **License**: GPL-3.0-only because of `mikrotik_api`. Replacing it with an in-repo
  client (~250 lines) is the only path back to MIT/Apache.
- **External prefix masks**: RouterOS does not expose them without LSA `body`, which
  hangs. Show LSA ids as “mask unknown”; local interface CIDRs are accurate.
- **API-SSL**: requires a certificate on the router. This router has none; plain API
  works. `insecure` only skips verification.
- **Plain API** sends credentials unencrypted; README warns and recommends TLS or a
  trusted management network. Config permission check warns.
- **DNS**: reverse lookups can be slow; 2 s timeout and per-run cache. `resolve=false`
  disables matching-by-DNS and auto names fall back to IPs.
- **Public JSON**: `data.json` and `changes.json` can expose topology and history;
  default redaction is address+sysinfo. Document `tags`/`ospf` redaction and that
  names remain visible.
- **Change history**: bounded to `history_runs`; partial polls suppress removals by
  design. History stores redacted data, so changing `redact` does not rewrite old runs.
- **All-router failure**: previous outputs stay in place, so the site can serve stale
  data until the next successful run; the exit code/log signal the failure.
- **Watch config**: config is not reloaded; changing routers requires a process
  restart. Write errors retry next tick.
- **Auto node ids**: FNV-1a hash of the IP keeps ids stable across DNS changes; the
  displayed name can still change and is recorded as `display_name_changed`.
- **Split output**: no map highlight, ghosts or focus links; the map cannot reach
  `changes.json` in another directory. `map_url` only adds a back-link on the changes
  page. Same-directory mode is required for the full experience.
- **Disabling changes**: `changes = false`/`--no-changes` never deletes existing
  `changes.html`/`changes.json`; stale history remains until the operator removes it.
- **Backgrounds**: light/dark must share dimensions; mismatch warns. Light-only is
  reused in dark mode.
- **No d3**: static positions + vanilla SVG keep the pages offline and dependency-free.
- **Browser/print**: modern evergreen browsers only; print CSS is basic and does not
  attempt full cartographic output.
