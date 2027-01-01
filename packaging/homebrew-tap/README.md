# EmuFleet for Homebrew

```sh
brew tap loruorg/tap
brew trust loruorg/tap
brew install --cask loruorg/tap/emufleet
```

[EmuFleet](https://github.com/loruorg/emufleet) opens Android apps in
windows of their own. `emufleet --help` is its command line, and `emufleet-mcp`
its MCP server for AI clients.

A workflow checks the latest EmuFleet release every 3 hours and updates
`Casks/emufleet.rb`. EmuFleet also updates itself.
