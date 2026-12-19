# Network tools

The Network section of a device has port mappings, and the settings that the
next start applies: the route, the DNS servers and a packet capture.

## Port mappings

| Kind | Direction | Notes |
|---|---|---|
| Emulator redirect | this computer to the device | Inside the emulator. It survives an adb restart and stops with the device. |
| adb forward | this computer to the device | Held by the adb server. It stops when the device disconnects. |
| adb reverse | the device to this computer | Lets an app in the emulator reach a dev server on this computer. |

Agents add a forward with the `add_port_forward` tool.

## DNS servers

Up to four servers, comma separated, passed as `-dns-server` at the next
start. Nothing changes the resolvers of a running emulator. A device with a
route uses encrypted DNS through the route when it can; see
[routes.md](routes.md).

## Packet capture

A capture writes every Ethernet packet of the device to a pcap file that
Wireshark opens.

- Live starts now and stops on Stop.
- From boot is passed as `-tcpdump` at the next start, to capture the boot.
  Stop clears it, and stops it on a device that runs with it.
- The file goes to `Documents/EmuFleet/captures` unless you choose another
  with Choose file.
- A capture stops when its file grows past 1 GB.
- The emulator console splits on spaces. On macOS and Linux a path with a
  space reaches it through a link in the temporary folder; on Windows a path
  with a space is refused.
- The section shows the packets and the size while a capture runs. Each read
  counts only the packets added since the last one.
