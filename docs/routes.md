# Routes

A route sends the traffic of a device through a proxy or a VPN. Save routes in
the library. Then assign one route to each device that needs one. Open the
routes from the Connect or Settings tab, from the Route row of a device, or
from the command palette ("Open proxies", "Open VPNs", "Check all routes").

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

## How a device uses a route

The emulator can use an HTTP proxy only. Thus each device with a route gets a
local gateway: an HTTP proxy on `127.0.0.1`, with a random port and random
credentials. The emulator uses the gateway as its proxy. The gateway sends each
connection through the route.

- Start: the gateway starts before the emulator. If the gateway cannot start,
  the device does not start. The command line holds credentials for that
  instance only. When the console of the emulator answers, the app gives the
  emulator the live credentials and the command-line credentials stop working.
- Change: a new route applies at once to a running device. The connections
  through the old route close.
- Stop: the gateway closes when the last instance of the device stops.

Devices on the same route share one connection engine. A gateway serves 512
connections at a time and closes a connection that moves no byte for 45
minutes.

## What a route covers

| Traffic | Through the route |
|---|---|
| TCP | Always, from the start of the emulator. |
| DNS | As encrypted DNS, after the boot, when the last check reached port 853. |
| UDP | Never. It is blocked after the boot on an image with root. |
| IPv6 | Never. It is blocked after the boot on an image with root. |

Until the guards are on, UDP, IPv6 and plain DNS leave from this computer
directly: from the start of the emulator to the end of the boot. On an image
with no root, UDP and IPv6 always leave directly.

DNS: when the last check of the route reached TCP port 853, the device uses
encrypted DNS through `one.one.one.one`. DNS then goes through the route as
TLS. When the route is removed, the device gets its old DNS settings back.
Without encrypted DNS, the resolver of this computer answers DNS.

UDP and IPv6: on a system image that allows root (`userdebug`), the app blocks
all UDP except DNS to the emulator resolver, and all IPv6 except loopback.

The guards go on as soon as the device answers on adb. The app applies them
again until the boot is complete, after each guest reboot and snapshot load,
and after each route change or check. Once a minute it looks at each running
device, and applies them again when the guest lost them. The Route row of each
device shows each kind of traffic and, when it goes direct, the reason.

## The gateway fails closed

If the route does not answer, the gateway answers `502`. It never sends a
connection directly. After three failed connections in a row, the device
state is `failed`. A target that does not answer in time does not count while
other connections through the route work. A connection that succeeds, or a
check that passes, sets the state to `active` again.

## Check

A check sends one HTTPS request to `www.cloudflare.com` through the route. It
shows the exit address, the country and the time for the request. It also
tries a TLS connection to `1.1.1.1` port 853 to find if encrypted DNS works.
A check takes 15 seconds at most. The app keeps the last 20 checks of each
route.

A check runs by itself after an import, an assignment and a start, when the
last check is older than 10 minutes, and every 10 minutes for each route that
a running device uses. "Check all" runs three checks at a time and writes the
results to disk in one write.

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

An HTTP proxy that an older version saved for a device moves into the library
at the first start. It stays assigned to its device. The old copy in
`network.json.bak` is deleted.
