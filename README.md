# SignalRust

SignalRust controls lighting over USB HID. It samples colors from a 2D canvas at each LED's position. Supported devices include MSI Mystic Light MS-7D99 motherboards, the Corsair Lighting Node Pro, and the FL-Esports CMK75 keyboard over wired USB. [How SignalRGB uses layouts](https://docs.signalrgb.com/guides/device-configuration/about-layouts/)

## Lighting Studio

Extract the Windows x64 release to the folder you want to keep and open `signalrust-tray.exe`. SignalRust opens Studio in your default browser using a local-only connection managed by the tray app. If the default browser fails to open Studio, SignalRust can open it in an installed copy of Chrome or Firefox. [Download the Windows x64 release](https://github.com/Phamtuandat/SignalRust/releases/latest)

- **Effects** searches and filters the local library, renders downloadable PNG previews, and edits or resets effect parameters. Select **MSI motherboard + CMK75** to send the effect to both devices. **Save** updates the profile. **Apply & play** also starts playback and reports active lighting after SignalRust sends the first frame.
- **Layout** selects, copies, imports, and exports JSON layouts. Place LEDs and LCD regions on one canvas, then reapply the effect to use the new placement.
- **Devices** lists USB HID endpoints and configures the controller used by each output. It includes a two-second color test that restores device settings, read-only MSI report diagnostics, and logs from the last playback session. Stop playback before testing LEDs or reading MSI reports.
- **Inputs** configures Windows desktop capture and system audio, as well as local PNG images and WAV files. When the profile leaves these inputs unset, Windows uses the primary display and default audio output for effects that require them.
- **Profiles** switches between packaged and custom profiles, copies the active profile, and imports or exports TOML. Set the search order for local Effects directories, `.nupkg` packages, and the installed SignalRGB library. Studio keeps named profiles beside its default TOML and new layouts in the active profile's `layouts` folder. Imported profiles resolve relative paths from their new location.
- **Settings** controls whether SignalRust minimizes to the tray on close and starts with Windows in the tray.

Studio uses `config.toml` next to the Windows executable by default. To select a custom TOML, open **Tray settings** from the SignalRust tray icon and use **Browse**. From a source checkout, run `cargo run --locked --release -- studio --config config.toml` and open the URL it prints. Keep the Studio command running while using the browser page.

### LCD layout and playback

1. On Windows, open **Layout** and choose **Quét lại màn hình** to find LCD outputs. Select a display and choose **Thêm LCD**. For HDMI and DisplayPort screens, use the Windows **Extend** display mode.
2. Drag each LCD region or enter its exact X, Y, width, and height. Use the corner handle to resize, arrow keys to nudge, Shift with an arrow key to move five units, and **Xếp theo Windows** to position desktop displays from their Windows arrangement. You can lock proportions, rotate the LCD content, and set the canvas size. Hold Shift and drag a strip point to move the entire LED strip.
3. Save the layout, then choose **Apply & play** or **Play profile**. Each LCD shows the region under its rectangle, while LEDs sample from the same effect frame. **Stop lighting** ends playback. You can also press **Esc** when using a fullscreen desktop LCD output.

The saved-effect preview in the layout editor uses the current draft geometry, including LCD rotation and the shared brightness setting. Studio checks the effect on sample frames before saving a playback profile.

Fullscreen desktop output uses the connected monitor identity saved in the layout. The main screen requires **Cho phép phủ màn chính** on its LCD region. When running Screen Ambience, choose a different capture display to avoid feedback. In **Inputs**, select the capture display from **Find displays** to keep that binding when Windows reorders the monitors.

USB output supports the Turing Smart Screen 3.5-inch Rev A with serial identity `USB35INCHIPSV2`. Close the vendor app so SignalRust can open the serial port. The USB panel shows the most recent frame its connection can deliver and retains its last image when playback stops. If the USB panel fails while other outputs are available, Studio reports it and the other outputs continue. Other USB LCD models need a matching driver. [Turing Rev A protocol](https://github.com/slipalison/bezel/blob/main/docs/reverse-engineering/protocol-turing-rev-a.md)

### Windows tray settings

- **Minimize to the system tray when closing** keeps lighting running when you close the native settings window. This setting is enabled by default. The SignalRust tray icon opens Studio. Right-click it for **Tray settings** and playback controls.
- **Start with Windows in the system tray** opens SignalRust in the background and starts the selected lighting configuration when you sign in. This setting is off by default and applies to the current Windows user. [How Windows starts apps at sign-in](https://learn.microsoft.com/windows/win32/setupapi/run-and-runonce-registry-keys)
- **Stop lighting** ends playback and restores the lighting configuration supported by each controller. Choose **Exit SignalRust** from the tray icon's context menu to stop playback and close the app.

## Play SignalRGB resources from `config.toml`

The TOML file selects the effect sources, layout, frame rate, and effect parameters. SignalRust reads local files directly and can run compatible effects while SignalRGB is closed. The Windows release ships with `source = "installed"`. This looks for `Effects` in the newest installation under `%LOCALAPPDATA%\VortxEngine`, followed by `WhirlwindFX\Effects` in the Windows Documents folder. Use `config.windows.toml` when running from a source checkout on Windows. The checkout's `config.toml` shows how to load a local SignalRGB 2.5.86 package. [SignalRGB file locations](https://docs.signalrgb.com/guides/installation-setup/file-locations/)

```toml
[signalrgb]
source = "installed"

[playback]
layout = "layouts/cmk75.json"
effect = "Static/Rainbow.html"
fps = 30

[playback.parameters]
speed = 50
vertical = false
```

Open PowerShell in the extracted release folder and run the commands below.

```powershell
.\signalrust.exe resources --config config.toml
.\signalrust.exe resource-preview rainbow.png --config config.toml --frame 30
.\signalrust.exe play --config config.toml --dry-run --frames 90
.\signalrust.exe play --config config.toml --frames 90
```

Set `source` to an `Effects` directory or `.nupkg` file to use a backup. For multiple libraries, use `sources`, for example `sources = ["backup/WhirlwindFX/Effects", "installed", "resources"]`. SignalRust warns about missing sources and continues when it finds a usable one. Effect paths are matched case-insensitively, with earlier sources taking precedence. Relative paths are resolved from the directory containing the TOML file.

`resources` lists effect paths and their sources. It checks the first frame of local effects with default parameters and reports runtime errors. Effects that require screen or audio inputs are marked unchecked. Use `resource-preview` or `play` with the corresponding inputs to test them. `resource-preview` writes a frame to a PNG file. `play` samples colors at the LED positions in the layout and sends them to the selected controllers. Omit `--frames` to run until you press `Ctrl+C`. Set `device`, `keyboard`, `zones`, or `arduino` in `[playback]` when the layout requires those options.

The local runtime executes JavaScript embedded in Lightscript HTML. It reads defaults from HTML `<meta>` tags and applies overrides from TOML. The 2D canvas supports rectangles, CSS colors, alpha, transforms, and RGBA screen data. The runtime reports a compatibility error for external scripts or SignalRGB APIs it does not support. [Lightscript structure](https://docs.signalrgb.com/developer/lightscripts/it-s-a-webpage/) · [Effect parameters](https://docs.signalrgb.com/developer/lightscripts/meta-tags-/)

All five bundled effects produced colored previews in testing. These were `Rainbow`, `Neon Shift`, `Side To Side`, `Solid Color`, and `Screen Ambience` with an input image. `Rainbow` also sent frames to the CMK75 over USB on macOS. Rendering 1,000 Rainbow frames in a dry run with the keyboard layout used about 10.4 MiB of peak RSS on macOS ARM64.

### Screen and audio synchronization

`config.screen.windows.toml` runs **Screen Ambience** from the SignalRGB installation. Use `monitors` to find the index for `monitor` in `[screen]`. Windows captures at 160×100 and supplies `engine.zone.imagedata` for HD mode. The other modes use HSL values sampled on a 28×20 grid. `screen.fps` caps the capture rate and defaults to 20. SignalRust implements approximations of the effect's color filters and blur. [Screen capture documentation](https://docs.signalrgb.com/guides/advanced-features/about-screen-capture/)

`config.audio.windows.toml` runs the bundled **Audio Spectrum** effect. It uses WASAPI loopback to analyze the default playback device. Lightscripts receive the signal level in dBFS, stereo width, spectral flatness, and 200 logarithmic frequency bands through `engine.audio`. The level also changes the background color so single-zone devices such as the CMK75 respond to audio. [SignalRGB Smart Tags](https://docs.signalrgb.com/developer/lightscripts/meter-tags/)

```powershell
.\signalrust.exe monitors
.\signalrust.exe play --config config.screen.windows.toml --frames 90
.\signalrust.exe play --config config.audio.windows.toml --frames 120
```

Use `--dry-run` to render from live inputs without sending colors over USB. For repeatable screen tests on macOS or Windows, use `config.screen.toml` with `source = "image"` and the path to a PNG in `[screen]`. For audio analysis from a WAV file, copy the audio configuration and set `source = "wav"` and `path = "local-test.wav"` in `[audio]`. SignalRust analyzes the WAV file without playing it. PNG and WAV paths are relative to the TOML file.

Screen Ambience and Audio Spectrum produced PNG previews from PNG and WAV fixtures on macOS. With the CMK75 layout, rendering 1,000 frames from a PNG used 11.0 MiB of peak RSS in Standard mode and 11.2 MiB in HD on macOS ARM64. Audio Spectrum used 9.6 MiB for 100 frames from a WAV fixture. On Windows 11 x64, GDI captured three known color patches on a 2560×1440 monitor, and WASAPI loopback detected a 1 kHz test tone. Work toward broader SignalRGB compatibility includes additional local resource and preset formats, more devices, game meters and OCR, fan control, and LCD support.

## SignalRGB backups

A backup of `Documents\WhirlwindFX` can include device arrangements and custom effects. SignalRust loads HTML directly from the `Effects` directory and uses its own layout JSON and playback TOML for LED positions and playback parameters. [SignalRGB backup and restore](https://docs.signalrgb.com/guides/installation-setup/backup-and-restore/)

## Keyboard and combined layouts

The Windows x64 release includes `signalrust.exe`, an HTML layout editor, and JSON templates for the keyboard alone or combined with the MSI motherboard. Extract the release and open `cmk75-layout.html` or `desk-layout.html` in a browser. [Download the Windows x64 release](https://github.com/Phamtuandat/SignalRust/releases/latest)

```powershell
.\signalrust.exe keyboards
.\signalrust.exe keyboard-layout my-cmk75.json
.\signalrust.exe canvas my-cmk75.json 18C060 --frames 24
.\signalrust.exe canvas signalrust-layout.json rainbow --frames 90
```

`keyboards` shows the USB IDs, model number, and RGB settings read from the firmware. `keyboard-layout` generates a template after detecting a wired CMK75. If several keyboard endpoints are available, use `--device INDEX` for a keyboard-only layout or `--keyboard INDEX` for a combined layout. In a combined layout, `--device INDEX` selects the MSI or Corsair controller.

Use the layout editor's open button to load a JSON file. Drag the keyboard to move it, use the round handle to rotate it, and use the square handle to resize it. You can also enter the center coordinates, width, and rotation, flip the keyboard horizontally, or add a CMK75 to an MSI or Corsair layout. Export the edited JSON and run `signalrust canvas`. See `layouts/msi-cmk75.json` for a combined example.

The CMK75 uses USB ID `3151:4015`, HID usage page and usage `FFFF:0002`, and model number `1086`. The model number distinguishes it from other ROYUAN devices with the same VID/PID. The editor draws its 81 keys and rotary knob. The controller path identified from SignalRGB 2.5.86 exposes **one RGB zone**. Rotation and resizing affect the visual layout, and the color is sampled at the keyboard's center. [CMK75 specifications](https://flesportsglobal.com/products/flesports-cmk75-tri-mode-mechanical-keyboard) · [Model number reference](https://github.com/dniminenn/sharkfin/blob/master/docs/BOARDS.md)

On macOS, SignalRust detected both the `3151:4011` receiver and the wired keyboard. The keyboard accepted 24 color frames over USB, and its RGB settings matched before and after the test. The receiver is listed separately. Lighting control uses the wired USB connection.

## Device detection and canvas playback

In PowerShell, run `.\signalrust.exe list` and `.\signalrust.exe probe` to check the board before playback. The Windows x64 release is cross-compiled with LLVM-MinGW. [Rust Windows UCRT target](https://dev-doc.rust-lang.org/stable/rustc/platform-support/windows-gnullvm.html)

```sh
cargo build --locked --release
cargo run --locked --release -- list
cargo run --locked --release -- probe
cargo run --locked --release -- preview layouts/msi-b760m.json rainbow msi-canvas.html
cargo run --locked --release -- canvas layouts/msi-b760m.json rainbow --dry-run
```

`list` displays supported HID endpoints by VID/PID and interface. `list --all` includes other HID devices. `probe` reads the MSI descriptor and settings report. If you have multiple endpoints, use the number after `msi:` in the list with `--device INDEX`.

Open the HTML generated by `preview` to see the effect, drag canvas points, change the LED count per header, and adjust brightness. Export the layout as JSON for the `canvas` command. Set the LED counts to match your hardware before running on the PC. The MSI sample layout uses two 24-LED strips at 35% brightness.

```sh
# Run 90 frames and restore the previous lighting settings
cargo run --locked --release -- canvas signalrust-layout.json rainbow --frames 90

# Run until you press Ctrl+C
cargo run --locked --release -- canvas signalrust-layout.json rainbow --fps 30

# Use a single sampled color per MSI header
cargo run --locked --release -- canvas signalrust-layout.json rainbow --zones
```

Each `path` contains `[x, y]` points with the origin at the top left. SignalRust spaces LEDs evenly along the path in wiring order. Reverse the points to change the strip direction. The reference plugin supports up to 120 LEDs per `jargb1` or `jargb2` header. `jrgb1` uses one color for the whole header. SignalRust reports a missing HID report or ARGB Gen2 query timeout and falls back to one color per MSI header. For Corsair, use `"device": "corsair"` with `channel1` and `channel2`.

## MSI motherboard protocol

The tested **MSI B760M GAMING PLUS WIFI DDR4 (MS-7D99)** has two `JARGB_V2` headers and one `JRGB` header. [MSI specifications](https://www.msi.com/Motherboard/B760M-GAMING-PLUS-WIFI-DDR4/Specification) · [MSI manual](https://download-2.msi.com/archive/mnu_exe/mb/B760MGAMINGPLUSWIFIDDR4_EN.pdf)

SignalRust uses the **185-byte MSI Mystic Light** protocol for VID/PID `1462:7D99`. The reference is `MSI_185Byte_Controller.js` in `Plugins/Msi/185 Byte Motherboard Controller/` in SignalRGB 2.5.86. The `0x7D99` entry at lines 2161–2172 lists two ARGB V2 headers and one RGB header. The plugin reads PIDs from this table and gets the motherboard name from WMI.

The plugin's SHA-256 is `78763b91d38ab9c1410599fb6ee2bf227dcbdeb5a50a560bcca3026c508f69db`. The Rust controller checks VID/PID `1462:7D99` and the HID report sizes before sending colors. It reads settings with `0x52`, uses a save flag of `0`, and restores the original settings on a normal exit or `Ctrl+C`. Per-LED mode uses `0x53` reports. The tested firmware answers the `01 80` Gen2 query with `01 5A`. SignalRust ran Rainbow in per-LED mode on this board. HID readback confirmed 24 configured LEDs per header during playback and all 185 settings bytes matched after the test. [MS-7D99 report 0x52 reference](https://github.com/stephenlzc/msi-mystic-light-web/blob/main/REQUIREMENTS.md)

## Corsair prototype

```sh
cargo build --locked --release
cargo run --locked --release -- list
cargo run --locked --release -- run 009bde 60 0
cargo run --locked --release -- run rainbow 60 30 --fps 30
```

The two numbers after the effect are the LED counts for channels 1 and 2. Enter `0` to skip a channel. The prototype supports 1 to 204 LEDs in total. Close any RGB software controlling the same device before running. Use `--device INDEX` if `list` shows multiple endpoints. Press `Ctrl+C` to return the active channels to firmware lighting.

For an Arduino emulating the Lighting Node Pro, use `--arduino` to enable the frame-start command and wait for a response after each packet. [SignalRGB Arduino guide](https://docs.signalrgb.com/developer/diy-arduino/)

## Installer analysis

The Windows installer was downloaded from the official site for local analysis and stored as `artifacts/Install_SignalRgb.exe`. It was 324,057,800 bytes with SHA-256 `2937696a73a47877be99962b1d328ba1bd2a10a2a9aa61f78edcb4b39efc3027`. The static analysis followed the public `reverse-engineering` skill at commit `c80130d`. [SignalRGB download](https://signalrgb.com/download/) · [Reverse-engineering skill](https://github.com/EncidXVII/claude-reverse-engineering-skill/blob/c80130dcb4ddbeb9f663352ff86ad72dd2d29c2a/skills/reverse-engineering/SKILL.md)

- The PE32 installer contains a Squirrel ZIP in the byte range `[0x27a30, 0x134bb303)`. The extracted package at `artifacts/unpacked/VortxEngine-2.5.86-full.nupkg` passed the ZIP CRC check. `VortxEngine.nuspec` identifies version `2.5.86`.
- The package contains an x64 `SignalRgb.exe`, Qt 6 and Qt WebEngine libraries, and JavaScript device plugins. The extracted `Qt6WebEngineCore.dll` takes up 206,933,192 bytes on disk. The original application's memory usage requires a runtime measurement. [SignalRGB device plugins](https://docs.signalrgb.com/developer/plugins/)
- The Corsair protocol reference is `lib/net45/Signal-x64/Plugins/Corsair/Legacy_Lighting_Controllers/Corsair_Lighting_Node_Pro.js` in the `.nupkg`, with a ZIP local header at offset `0x488dee3`. Lines 2–3 and 49–51 identify VID/PID `1b1c:0c0b` and interfaces `-1`, `0`, and `2`. Lines 127–149 and 172–238 describe the 65-byte HID reports, mode command `0x38`, color command `0x32` for each RGB channel in batches of up to 50 LEDs, commit command `0x33`, and Arduino command `0x34`.

## Memory and testing

The frame loop reuses color buffers and HID reports. The MSI canvas uses up to 723 bytes of RGB data. LED positions and distances along each path are computed before playback. `bench` generates 100,000 frames and 1,800,000 reports for a 204-LED Corsair layout. Use `--dry-run --frames 100000` to measure MSI canvas mapping without USB writes.

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo check --locked --target x86_64-pc-windows-msvc
cargo build --locked --release
/usr/bin/time -l target/release/signalrust bench 100000
/usr/bin/time -l target/release/signalrust canvas layouts/msi-b760m.json rainbow --dry-run --frames 100000
```

Tests cover HID report sizes, LED positions along strips, packet order, LED limits, Arduino mode, and transport errors. A dry run of 100,000 frames for the sample layout with 49 LEDs used about 6.7 MiB of peak RSS on macOS ARM64. For a memory comparison with SignalRGB, run both applications on the same Windows machine with the same device, LED count, and effect.
