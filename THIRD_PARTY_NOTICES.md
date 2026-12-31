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

## notify and trash

- Packages: [`notify` 9.0.1](https://github.com/notify-rs/notify), [`trash` 5.4.2](https://github.com/Byron/trash-rs)
- Licenses: CC0-1.0 (`notify`), MIT (`trash`)
- Use: compiled into EmuFleet; tell when a file changes in the folder of an
  emulator, and move files to the system's trash

## Android Emulator gRPC service definition

- File: `emulator_controller.proto` from the Android Emulator 36.2.12
  (build 14214601), part of the Android SDK
- License: Apache-2.0
- Copyright: 2018 The Android Open Source Project
- Use: a subset is in `src-tauri/src/grpc/proto/`, with the Rust client code
  made from it; EmuFleet uses it to read frames from and send touch input to
  the emulator

The file is changed: only the calls and messages that EmuFleet uses are kept.
The complete
[Apache-2.0](https://www.apache.org/licenses/LICENSE-2.0) terms are on the
Apache web site.

## tonic and prost

- Packages: [`tonic` 0.14](https://github.com/hyperium/tonic),
  [`tonic-prost` 0.14](https://github.com/hyperium/tonic) and
  [`prost` 0.14](https://github.com/tokio-rs/prost)
- License: `tonic` and `tonic-prost` MIT, `prost` Apache-2.0
- Use: compiled into EmuFleet; the gRPC client for the emulator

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
