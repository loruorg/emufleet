# Game controls

Game controls turn keys, the mouse and a gamepad into touches on a device.

## Use

- Select Game controls in the device menu to open the editor on the screen.
  Add a control, drag it, and set its key and gamepad button. Select Save.
- Press ⌘G (macOS) or Ctrl+G (Windows, Linux) while the screen has the
  keyboard to turn the controls on. Press it again to turn them off. When a
  profile exists, Controls on and Edit controls also show under the screen.
- Ctrl+drag (also ⌘+drag on macOS) pinches with two fingers around the
  screen center. Shift+Ctrl+drag turns with two fingers. Ctrl+wheel and a
  trackpad pinch zoom.

## Profiles

A profile is for one app on all devices, or for all apps on one device. The
app in front is read every 3 seconds while the controls are on, and the
profile changes with it. The order is: the app on this device, the app on all
devices, then the device.

Positions are fractions of the screen, so a profile fits each screen size.
Profiles are in `keymaps.json` in the data folder. Export and Import
write and read one profile as a JSON file.

## Controls

| Control  | Input                                                  |
| -------- | ------------------------------------------------------ |
| Tap      | The key taps the point.                                |
| Hold     | The finger is down while the key is down.              |
| Repeat   | The point is tapped 1 to 30 times a second.            |
| Swipe    | The key plays a swipe to the end point.                |
| Joystick | WASD or the arrow keys, or the left stick.             |
| Aim      | The aim key turns aim on. The mouse moves the camera.  |
| Fire     | Left click holds the point while aim is on.            |

Esc always stops aim. Each control that is down has its own finger, so a
joystick, aim and taps work at the same time. This needs the emulator's gRPC
service, which each device that EmuFleet starts has.

Game input goes through the normal input commands (`send_pointer` with a
finger), so a sync group copies it to its devices.

## Gamepads

| Platform | Web view   | Gamepads                                                      |
| -------- | ---------- | ------------------------------------------------------------- |
| Windows  | WebView2   | Yes.                                                          |
| macOS    | WKWebView  | Yes. `navigator.getGamepads` is there on macOS 26.            |
| Linux    | WebKitGTK  | Only when WebKitGTK uses libmanette. The Debian 13 package does. The Ubuntu 26.04 package does not. |

A web view shows a gamepad only after a button on it is pressed. When the web
view has no Gamepad API, the editor says so and keys and the mouse still work.
