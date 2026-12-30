# bt-hsp-ag-keeper

A tiny, zero-dependency Windows utility in Rust that advertises Bluetooth SDP UUID **`0x1112` (Headset Audio Gateway / HSP AG)** and replies `OK` to HSP AT commands so **Sony WH-CH510** (and similar HSP-dependent headsets) automatically reconnect on Windows 11.

## The Root Cause

When Sony WH-CH510 headphones power on, their firmware initiates an ACL connection to the last-connected host and queries its local SDP server for legacy UUID **`0x1112`** (`HeadsetAudioGateway`):

```text
WH-CH510 -> Windows:  SDP_ServiceSearchRequest  (UUID 0x1112)
Windows  -> WH-CH510: SDP_ServiceSearchResponse (TotalServiceRecordCount = 0)
WH-CH510 -> Windows:  HCI Disconnect (Reason 0x13: Remote User Terminated)
```

Modern Windows 11 builds advertise **`0x110A`** (A2DP Audio Source) and **`0x111F`** (HFP Hands-Free AG), but no longer advertise **`0x1112`**. Because the WH-CH510 has no companion app or firmware updates, it immediately hangs up instead of proceeding to A2DP stereo audio.

See [docs/INVESTIGATION.md](docs/INVESTIGATION.md) for the full write-up: which common Reddit/SuperUser fixes were tested and why they fail, the raw Windows ETW HCI/SDP packet decode, and a 5-line command to check if your own headset has the same issue.

## How It Works

1. Binds a local Bluetooth RFCOMM listening socket (`AF_BTH`, `BT_PORT_ANY`).
2. Registers a standard Bluetooth SIG SDP record for **`0x1112`** (`HeadsetAudioGateway`) via `WSASetServiceW(BTH_SET_SERVICE)`.
3. Blocks in kernel `accept()` at **0.00% CPU**. When the headset connects on power-on, it replies `\r\nOK\r\n` to the headset's HSP AT handshake (`AT+BRSF`, `AT+CIND`, `AT+CMER`, etc.) in <100 ms so the headset immediately opens **A2DP stereo audio + AVRCP** (~3.5 s total reconnect time).

## Highlights

- **Zero external crates** — direct Win32 `ws2_32` + `kernel32` FFI (~113 KB release binary, ~5 MB RAM, 0.00% idle CPU).
- **No administrator privileges, no registry edits, no driver changes** — the SDP record lives strictly in kernel memory for the lifetime of the process and is removed automatically by Windows on exit.
- **Single-instance guard** via a per-user mutex (`Local\bt-hsp-ag-keeper-0x1112`).
- **Silent release build** (`windows_subsystem = "windows"`) with startup retry if Bluetooth is still initializing at Windows login.

## Download or Build

Download the prebuilt `bt-hsp-ag-keeper.exe` from [Releases](https://github.com/DominikKowalczyk/bt-hsp-ag-keeper/releases), or build from source with the Rust MSVC toolchain on Windows (`x86_64-pc-windows-msvc`):

```powershell
cargo test
cargo build --release
```

The release binary is produced at `target\release\bt-hsp-ag-keeper.exe`.

## Run Automatically at Windows Login

Create a shortcut to `target\release\bt-hsp-ag-keeper.exe` inside your Startup folder (`Win + R` → `shell:startup`), or run in PowerShell:

```powershell
$exe = (Resolve-Path .\target\release\bt-hsp-ag-keeper.exe).Path
$lnk = Join-Path ([Environment]::GetFolderPath('Startup')) "bt-hsp-ag-keeper.lnk"
$sc  = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
$sc.TargetPath = $exe
$sc.Save()
```

To uninstall, stop `bt-hsp-ag-keeper.exe` in Task Manager and delete the shortcut from `shell:startup`.

## Notes

- The headphones must have this PC as their **last connected** device (standard single-point WH-CH510 behavior). If you used them with a phone or another PC in between, click **Connect** once on Windows so this PC becomes the last connected host again.

## License

[MIT](LICENSE)
