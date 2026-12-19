# Privacy

EmuFleet collects nothing. It has no telemetry, analytics, crash reports, ads
or account. Nothing about you, your computer or your devices is sent to us.

EmuFleet connects only to:

- `dl.google.com`, for the Android SDK tools and system images you install.
- `github.com`, to check for a new EmuFleet version at launch and to download
  it. The files come from GitHub's download host,
  `release-assets.githubusercontent.com`. You can turn the check off in
  Settings.
- `github.com/XTLS/Xray-core`, only when you download the Xray core for a
  route.
- `www.cloudflare.com/cdn-cgi/trace`, through a route, only when you check
  that route, to show its exit address.
- The proxy and VPN servers that you add for routes.

The local API and MCP server are off by default. When you turn them on, they
listen only on `127.0.0.1` and accept only requests with your token.

Your virtual devices run Android, and Android makes its own connections, as a
phone does. For example, a Google Play system image connects to Google.

EmuFleet keeps its data in its own folders on your computer: an `emufleet`
folder in your user data folder and one in your cache folder, and
`com.emufleet.desktop` folders for the log and the window's web data. On
Windows everything is in `%LOCALAPPDATA%\com.emufleet.desktop`. Delete these
folders to remove everything.

The website emufleet.com has its own policy at
[emufleet.com/privacy](https://emufleet.com/privacy).

Questions: [open an issue](https://github.com/loruorg/emufleet/issues).

Effective 19 December 2026.
