# EmuFleet for Homebrew

```sh
brew tap loruorg/tap
brew trust loruorg/tap
brew install --cask loruorg/tap/emufleet
```

[EmuFleet](https://github.com/loruorg/emufleet) installs the Android SDK and
runs Android virtual devices from one window. `emufleet --help` is its command
line, and `emufleet-mcp` its MCP server for AI clients.

A workflow checks the latest EmuFleet release every 3 hours and updates
`Casks/emufleet.rb`. EmuFleet also updates itself.
