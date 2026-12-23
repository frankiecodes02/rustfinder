# rustfinder

A fast file search for Windows. Press **Alt+Space** anywhere, type part of a
name, and press Enter to open the file.

## Install

You need 64-bit Windows 10 or 11. No administrator rights are needed.

1. Download `rustfinder-setup.exe` from the
   [latest release](https://github.com/frankiecodes02/rustfinder/releases/latest),
   or use the copy you were sent.
2. Run it. Windows may say **"Windows protected your PC"**, because the
   installer is not signed. If you got the file from the link above or from
   someone you trust, click **More info**, then **Run anyway**.
3. Leave **Start rustfinder when I sign in to Windows** ticked if you want the
   shortcut to always work, then click **Next** and **Install**.
4. Leave **Start rustfinder now** ticked and click **Finish**.

The first time, rustfinder reads the names of all files on your drives. This can
take a moment. After that, searches are instant.

## Use

| Press | To |
| --- | --- |
| **Alt+Space** | Open the search window, or hide it again |
| **↑** / **↓** | Select a result |
| **Enter** or click | Open it |
| **Ctrl+Enter** or Ctrl+click | Show it in its folder |
| **Esc** | Hide the window |

| Type | To find |
| --- | --- |
| `report` | Files with "report" in the name. The best matching programs (`.exe`) come first |
| `holiday jpg` | Files that match both words. One of them may be in the name of a folder the file is in |
| `/steamapps` | Folders with that name |
| `@weather tomorrow` | A Google search, opened in your default browser |

Drag the window with the left mouse button to move it. It is back in the centre
the next time you open it.

## Settings

Click the cog in the top right corner of the search window. You can choose from ten
colour schemes, make the window transparent, and change the size of the results.
On Windows 11 there are also frosted glass, a coloured border and a choice of
corners. Changes are saved right away.

## Good to know

- **It keeps running in the background** so that Alt+Space works. To quit it,
  end `rustfinder` in Task Manager. To start it again, open rustfinder from the
  Start menu.
- **If Alt+Space does nothing**, open rustfinder from the Start menu. It tells you
  if another program, such as PowerToys, already uses that shortcut.
- **It searches names, not the contents of files.** It covers internal and USB
  drives, but not network drives.
- **Your file names stay on your PC.** The list is stored in
  `%LOCALAPPDATA%\rustfinder`. What you type after `@` is sent to Google when you
  press Enter. rustfinder also asks GitHub once a day whether there is a newer
  version, without sending anything about you or your files.

## Update

When there is a newer version, a blue bar appears in the search window. Click it,
and rustfinder downloads the new version, installs it and starts again.

Versions before 0.1.2, which were called quickfind, cannot do this. To update
those, download and run the
[latest installer](https://github.com/frankiecodes02/rustfinder/releases/latest).
It replaces quickfind, so there is no need to uninstall that first.

## Uninstall

Open **Settings > Apps > Installed apps**, find rustfinder, and choose
**Uninstall**. This also removes the list of file names, the settings and the startup entry.

## Build it yourself

### Windows

Install Rust and the build tools, then open a new terminal:

```powershell
winget install Rustlang.Rustup
winget install BrechtSanders.WinLibs.POSIX.MSVCRT
```

In the project folder:

```powershell
rustup default stable-x86_64-pc-windows-gnu
cargo test
cargo build --release
```

The program is `target\release\rustfinder.exe`. If a copy started from there is
running, end it in Task Manager before you build again.

To build the installer:

```powershell
winget install JRSoftware.InnoSetup
powershell -ExecutionPolicy Bypass -File installer\build.ps1
```

This creates `target\installer\rustfinder-setup.exe`. The version number comes
from `Cargo.toml`.

### Linux

There is no installer for Linux. Run `cargo build --release` and bind
`target/release/rustfinder` to a shortcut in your desktop settings. There,
rustfinder closes after each search instead of staying in the background.
