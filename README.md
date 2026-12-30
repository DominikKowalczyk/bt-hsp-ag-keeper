# bt-hsp-ag-keeper

Tiny, zero-dependency Windows utility in Rust that advertises Bluetooth SDP UUID **`0x1112` (Headset Audio Gateway / HSP AG)** in Windows' local SDP server so **Sony WH-CH510** headphones automatically reconnect on Windows 11.

## Why This Exists

When Sony WH-CH510 headphones power on, their firmware initiates an ACL connection to the last-connected PC and sends an `SDP_ServiceSearchRequest` for legacy UUID **`0x1112`** (`HeadsetAudioGateway`):

```text
WH-CH510 -> Windows:  SDP_ServiceSearchRequest  (UUID 0x1112)
Windows  -> WH-CH510: SDP_ServiceSearchResponse (TotalServiceRecordCount = 0)
WH-CH510 -> Windows:  HCI Disconnect (Reason 0x13: Remote User Terminated)
```

Windows 11 advertises `0x110A` (A2DP Audio Source) and `0x111F` (HFP Hands-Free AG), but no longer advertises `0x1112`. Because the WH-CH510 has no firmware updates, advertising `0x1112` in Windows' local SDP server via `WSASetServiceW(BTH_SET_SERVICE)` lets the headphones pass their SDP check and immediately proceed to A2DP stereo auto-reconnect.

## Design

- **Zero external crates** — direct Win32 `ws2_32` + `kernel32` FFI.
- **0.00% CPU idle** — registers the in-memory SDP record once and blocks on `Sleep(INFINITE)`.
- **Zero registry/driver modifications** — SDP record lives strictly in kernel memory for the lifetime of the process.
- **Single-instance guard** via `Local\bt-hsp-ag-keeper-0x1112` mutex.
- **Silent release binary** (`windows_subsystem = "windows"` in release builds; console output in debug builds).

## Build & Test

```powershell
cargo test
cargo run -- --self-test
cargo build --release
```

## Run Silently at Windows Login

Create a shortcut in `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup` pointing to `target\release\bt-hsp-ag-keeper.exe`, or register a per-user Scheduled Task on logon.
