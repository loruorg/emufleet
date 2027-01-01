# EmuFleet for Scoop

```powershell
scoop bucket add loruorg https://github.com/loruorg/scoop-bucket
scoop install loruorg/emufleet
```

[EmuFleet](https://github.com/loruorg/emufleet) opens Android apps in
windows of their own. `emufleet --help` is its command line, and `emufleet-mcp`
its MCP server for AI clients.

A workflow checks the latest EmuFleet release every 3 hours and updates
`bucket/emufleet.json`. Update with `scoop update emufleet`.
