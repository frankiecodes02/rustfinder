# quickfind

A fast file search for Windows. Press **Shift+Win** anywhere, type part of a
name, and press Enter to open the file.

## Install

You need 64-bit Windows 10 or 11. No administrator rights are needed.

1. Download `quickfind-setup.exe` from the
   [latest release](https://github.com/frankiecodes02/quickfind/releases/latest),
   or use the copy you were sent.
2. Run it. Windows may say **"Windows protected your PC"**, because the
   installer is not signed. If you got the file from the link above or from
   someone you trust, click **More info**, then **Run anyway**.
3. Leave **Start quickfind when I sign in to Windows** ticked if you want the
   shortcut to always work, then click **Next** and **Install**.
4. Leave **Start quickfind now** ticked and click **Finish**.

The first time, quickfind reads the names of all files on your drives. This can
take a moment. After that, searches are instant.

## Use

| Press | To |
| --- | --- |
| **Shift+Win** | Open the search window, or hide it again |
| **↑** / **↓** | Select a result |
| **Enter** or click | Open it |
| **Ctrl+Enter** or Ctrl+click | Show it in its folder |
| **Esc** | Hide the window |

| Type | To find |
| --- | --- |
| `report` | Files with "report" in the name |
| `holiday jpg` | Files that match both words. One of them may be in the name of a folder the file is in |
| `/steamapps` | Folders with that name |
| `@weather tomorrow` | A Google search, opened in Firefox (which must be installed) |

Drag the window with the left mouse button to move it. It is back in the centre
the next time you open it.

## Good to know

- **It keeps running in the background** so that Shift+Win works. To quit it,
  end `quickfind` in Task Manager. To start it again, open quickfind from the
  Start menu.
- **It searches names, not the contents of files.** It covers internal and USB
  drives, but not network drives.
- **Your file names stay on your PC.** The list is stored in
  `%LOCALAPPDATA%\quickfind`. Only what you type after `@` is sent to Google,
  when you press Enter.

## Update

Run the newer `quickfind-setup.exe`. It closes and replaces the old version.

## Uninstall

Open **Settings > Apps > Installed apps**, find quickfind, and choose
**Uninstall**. This also removes the list of file names and the startup entry.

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

The program is `target\release\quickfind.exe`. If a copy started from there is
running, end it in Task Manager before you build again.

To build the installer:

```powershell
winget install JRSoftware.InnoSetup
powershell -ExecutionPolicy Bypass -File installer\build.ps1
```

This creates `target\installer\quickfind-setup.exe`. The version number comes
from `Cargo.toml`.

### Linux

There is no installer for Linux. Run `cargo build --release` and bind
`target/release/quickfind` to a shortcut in your desktop settings. There,
quickfind closes after each search instead of staying in the background.
