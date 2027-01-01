# Routes

A route sends the traffic of a phone and all its apps through a proxy or a VPN.
Save routes in the library, then choose one under Internet in the settings of
the phone. Open the routes from the Connect or Settings tab, or from the command palette ("Open
proxies", "Open VPNs", "Check all routes").

## Protocols

| Protocol | Engine | Notes |
|---|---|---|
| HTTP | built in | The proxy must accept `CONNECT`. |
| HTTPS | built in | HTTP proxy with TLS to the proxy. |
| SOCKS4, SOCKS4a | built in | A host name goes to the proxy as 4a. SOCKS4 cannot reach IPv6. |
| SOCKS5 | built in | User name and password login. Host names go to the proxy unresolved. |
| Shadowsocks | built in | `ss://` links. AEAD and 2022 ciphers only. Plugins are not supported. |
| VLESS, VMess, Trojan | Xray core | Transports tcp, ws, grpc, httpupgrade, xhttp; security none, tls, reality. |
| WireGuard | built in | One `[Peer]` per config. TCP only, in user space: no network adapter and no admin rights. |

The app does not include the Xray core. "Download the core" in Connect >
Proxies downloads the pinned release for this computer from the Xray project,
checks its SHA-256, and keeps it in the data folder. The protocol menu of the
form says which protocols need the core while it is missing.

Import and save refuse a route that the engine cannot run: a Shadowsocks
cipher that is not AEAD, a share link that the Xray core refuses (for example
REALITY with no public key).

## How a phone uses a route

Each open app of a phone with a route gets a local gateway: an HTTP proxy on `127.0.0.1`,
with a random port and random credentials. The app uses the gateway as its
proxy, and the gateway sends each connection through the route.

- Start: the gateway starts before the app. If the gateway cannot start, the
  app does not start.
- Change: a new route applies at once to an open app. The connections through
  the old route close.
- Close: the gateway closes with the app.

Apps on the same route share one connection engine. A gateway serves 512
connections at a time and closes a connection that moves no byte for 45
minutes.

## What a route covers

All TCP connections of the app and of its web pages go through the route, and
the route looks up the names. An app with a route sends no UDP, so it has no
direct WebRTC calls and no HTTP/3, and it does not search for devices in your
network.

If the route does not answer, the gateway answers `502`. It never sends a
connection directly.

## Check

A check sends one HTTPS request to `www.cloudflare.com` through the route. It
shows the exit address, the country and the time for the request. A check takes
15 seconds at most. The app keeps the last 20 checks of each route.

A check runs by itself after an import. "Check all" runs three checks at a
time.

## Import

Paste text, choose a file, or drop files on the window while the import screen
is open. The app finds the format:

- One proxy on each line: `host:port`, `host:port:user:pass`,
  `user:pass@host:port`, `user:pass:host:port`, `[ipv6]:port`, or a link with
  the scheme `http`, `https`, `socks4`, `socks4a`, `socks5`, `socks5h`,
  `socks`, `ss`, `vless`, `vmess` or `trojan`. Blank lines and lines that start
  with `#` are skipped. A line with no scheme uses the protocol you select.
- The JSON file of an export.
- One or more WireGuard configs. A `# Name = ...` comment gives the name.

The preview shows each item, its error, and if the route is saved already.
Only the items you select are saved. A saved route is not saved again.

## Export

- Text: one line for each proxy, the share links as saved, and a full `.conf`
  block for each WireGuard route.
- JSON: all fields. Import reads it back unchanged.

"Save as a file" opens the save dialog of the system. The app writes the file
so that only your user can read it. An export contains passwords and keys.
Keep it safe.

## Storage

The library is the file `routes.json` in the data folder. On macOS and Linux,
only your user can read it. It contains passwords and keys. The app interface
and the local API never receive them.
