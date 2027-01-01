# Third-Party Notices

EmuFleet uses the following projects under their own licenses.

## boringtun

- Package: [`boringtun` 0.7.1](https://github.com/cloudflare/boringtun)
- License: BSD-3-Clause
- Copyright: 2019 Cloudflare, Inc.
- Use: compiled into EmuFleet; runs the WireGuard protocol for VPN routes

```text
Copyright (c) 2019 Cloudflare, Inc. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

    1. Redistributions of source code must retain the above copyright
       notice, this list of conditions and the following disclaimer.
    2. Redistributions in binary form must reproduce the above copyright
       notice, this list of conditions and the following disclaimer in the
       documentation and/or other materials provided with the distribution.
    3. Neither the name of the copyright holder nor the names of its
       contributors may be used to endorse or promote products derived from
       this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

WireGuard is a registered trademark of Jason A. Donenfeld.

## smoltcp

- Package: [`smoltcp` 0.14.0](https://github.com/smoltcp-rs/smoltcp)
- License: 0BSD
- Copyright: smoltcp contributors
- Use: compiled into EmuFleet; the TCP/IP stack inside a WireGuard tunnel

## shadowsocks

- Package: [`shadowsocks` 1.25.0](https://github.com/shadowsocks/shadowsocks-rust)
- License: MIT
- Copyright: 2017 Y. T. CHUNG
- Use: compiled into EmuFleet; the client side of Shadowsocks routes

## base64 and percent-encoding

- Packages: [`base64` 0.23](https://github.com/marshallpierce/rust-base64) and
  [`percent-encoding` 2.3](https://github.com/servo/rust-url)
- License: MIT OR Apache-2.0
- Use: compiled into EmuFleet; decode WireGuard keys and proxy share links

## Xray-core

- Project: [Xray-core](https://github.com/XTLS/Xray-core)
- Version: 26.10.21
- License: MPL-2.0
- Use: runs VLESS, VMess and Trojan routes as a separate process

EmuFleet does not bundle or distribute Xray-core. When the user selects
"Download the core" in Connect > Proxies, EmuFleet downloads the unmodified release
archive for the computer from the upstream GitHub release, checks its pinned
SHA-256, and keeps the `xray` executable and its `geoip.dat` and `geosite.dat`
files in the EmuFleet data folder. The source code and the complete
[MPL-2.0](https://github.com/XTLS/Xray-core/blob/main/LICENSE) terms are in
the upstream repository.

## GeoNames

- Data: [`cities15000`, `countryInfo` and `admin1CodesASCII`](https://www.geonames.org)
- License: [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)
- Changes: fewer columns, names of large cities in other languages added
- Use: part of EmuFleet, the search for a place and the names on the map

## Natural Earth

- Data: [countries, lakes, urban areas and populated places](https://www.naturalearthdata.com), 1:10m,
  the countries as [`world-atlas` 2](https://github.com/topojson/world-atlas) (ISC)
- License: public domain
- Changes: simplified shapes
- Use: part of EmuFleet, the map

## Facts about phone models

The catalog of models in `src-tauri/src/phones/catalog` has facts from public
sources. Each file names its own.

- [OpenGL ES Hardware Database](https://opengles.gpuinfo.org) by Sascha Willems,
  [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/): graphics, sensors
  and features. Changed: written as JSON, with a type for each sensor.
- [TAC Database](https://github.com/MoazEb/tac-database), MIT: type codes of
  IMEIs
- [MAC address register](https://standards-oui.ieee.org) of the IEEE: address
  prefixes of the makers
- [Time zone database](https://www.iana.org/time-zones), public domain: time
  zones and the places of their cities
- [Open-Meteo](https://open-meteo.com) with Copernicus DEM,
  [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/): heights of cities
