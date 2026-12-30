# EmuFleet for Scoop

```powershell
scoop bucket add loruorg https://github.com/loruorg/scoop-bucket
scoop install loruorg/emufleet
```

[EmuFleet](https://github.com/loruorg/emufleet) installs the Android SDK and
runs Android virtual devices from one window. `emufleet --help` is its command
line, and `emufleet-mcp` its MCP server for AI clients.

A workflow checks the latest EmuFleet release every 3 hours and updates
`bucket/emufleet.json`. Update with `scoop update emufleet`.
