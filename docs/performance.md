# Pause, eco mode and the live view

## Pause

Pause freezes a running device. The virtual machine stops and keeps its
state, and the emulator process stays. Resume continues where it stopped. The
clock of the device does not move while it is paused.

Pause and Resume are in the device menu, the batch dock, the command palette
("Pause device", "Resume device") and the API (`pause_device`,
`resume_device`). A paused device shows its last frame, dimmed, with a
Resume button.

While a device is paused, adb commands to it fail at once with "... is
paused. Resume it first.": adb keeps the connection, but the device cannot
answer. Stop resumes the device first, so its recordings finish and Quick
Boot saves its state.

## Eco mode

Settings > Fleet defaults > "Eco mode for devices in the background". It is
off by default.

A device is in the background when no EmuFleet window shows its screen: the
window is hidden or minimized, the main window shows another tab or another
device, or the device is not on the wall. With eco mode on, a running device
that stays in the background for 5 seconds gets a low process priority. Its
normal priority comes back within a second of the next time a window shows
it. The Live view section of the device shows its priority now.

| OS | Low priority | How it comes back |
|---|---|---|
| macOS | `taskpolicy -b`: the Darwin background band. The lowest CPU priority, slower disk, and the efficiency cores on Apple silicon. | `taskpolicy -B` |
| Linux | `chrt --batch --all-tasks`: every thread in `SCHED_BATCH`. | `chrt --other --all-tasks` |
| Windows | Priority class `BelowNormal`. | `Normal` |

A user cannot lower the nice value of a process again without root, so eco
mode does not use `nice`.

The live view of a device that no window shows stops in every mode. With eco
mode on, a stream in a window that the OS reports as hidden or minimized also
drops to 1 frame a second.

## Frame rate limit

The Live view section of each device has a frame rate limit: no limit, or 24,
15, 10, 5 or 1 frames a second. It applies to every window that shows the
device, at once.

## Measured

On a MacBook Pro M4 Max, emulator 36.6.11, an Android 14 (API 34) arm64 image
with 4 cores and 4 GB, at the home screen, as CPU time of the emulator process
over 30 seconds (100% is one core):

| State | CPU |
|---|---|
| Running, no window shows it | 3.5% |
| Paused | 0.4% |
