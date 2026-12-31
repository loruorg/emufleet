# Appium and adb

An Android app that is open on this computer can be a device for `adb`, so
Appium and Android Studio can use it.

## Give an app an address

Open the details of the app and turn on "Appium and adb". The line below the
switch has the command to connect. The same from a shell:

```sh
emufleet call update_computer_app '{"app_id": "Notes", "adb": true}'
```

The answer has the address in `adbAddress`, for example `127.0.0.1:47500`. The
app keeps it. An app that was open while you changed this needs a new start:

```sh
emufleet call close_computer_app '{"app_id": "Notes"}'
emufleet call open_computer_app '{"app_id": "Notes"}'
adb connect 127.0.0.1:47500
```

If another program uses the port when the app opens, the app gets a new one.

Only programs on this computer can connect, and only with your adb key in
`~/.android/adbkey`. `adb` makes that key the first time it runs.

## Run Appium

```sh
npm install -g appium
appium driver install uiautomator2
appium
```

Capabilities for the session:

```json
{
  "platformName": "Android",
  "appium:automationName": "UiAutomator2",
  "appium:udid": "127.0.0.1:47500",
  "appium:appPackage": "org.example.notes",
  "appium:appActivity": ".MainActivity",
  "appium:noReset": true,
  "appium:skipDeviceInitialization": true,
  "appium:skipUnlock": true
}
```

A session can find views, tap, type, scroll, go back, turn the screen, read the
page source and take pictures. The app needs `skipDeviceInitialization` and
`skipUnlock`, because it has no lock screen and does not run Appium's helper
app.

## Several apps at once

Duplicate an app to test it with two accounts. Each copy has its own data and
its own address. Give each session another `appium:systemPort`, for example
8200 and 8201.
