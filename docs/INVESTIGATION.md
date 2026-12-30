# Why We Built `bt-hsp-ag-keeper` (Investigation Log)

Sony **WH-CH510** headphones auto-connect reliably to phones and laptops, yet on modern Windows 11 builds they sit disconnected after powering on until you manually click **Connect**.

Before writing this utility, we tested the standard fixes recommended across SuperUser, Reddit, and Microsoft forums — and then traced the raw Bluetooth HCI/L2CAP/SDP traffic inside Windows to find the real cause.

## Common Forum Fixes That Did *Not* Solve It

| Commonly Suggested Fix | Typical Source | Result & Why It Fails Here |
| --- | --- | --- |
| Set **Bluetooth Support Service** (`bthserv`) and **`BluetoothUserService`** to **Automatic** | [SuperUser #1772390](https://superuser.com/questions/1772390/bluetooth-headphones-get-paired-but-dont-autoconnect-on-windows-11) | Starting `BluetoothUserService` and setting `Start = 2` had no effect — Windows' SDP server still returns 0 records for `0x1112`. |
| Disable **USB Selective Suspend** / USB power saving | [r/ASUS — BT400 fixes](https://www.reddit.com/r/ASUS/comments/ivd4eb/asus_bt400_dongle_some_possible_fixes_support/) | Checking `DEVPKEY_Device_PowerData` proved the Bluetooth adapter and its entire USB hub chain stayed in **`D0` (Fully On)** even while idle; disabling Selective Suspend made no difference. |
| Clean-reinstall adapter driver (`ASUS USB-BT400` / Broadcom `bcbtums.sys`) | [r/ASUS — BT400 fixes](https://www.reddit.com/r/ASUS/comments/ivd4eb/asus_bt400_dongle_some_possible_fixes_support/) | Reinstalling the official driver cleanly and rebooting did not change Windows' local SDP table (`BTHPORT\Parameters\Services`). |
| Unpair, factory-reset headphones, and pair fresh | [r/SonyHeadphones](https://www.reddit.com/r/SonyHeadphones/comments/19atf99/cannot_pair_sony_wh1000xm5_headphones_to_windows/) | Clean re-pairing restored `Auth=True, Remembered=True` and all 9 audio/AVRCP/HFP endpoints, but power-on auto-reconnect still failed identically. |
| Update headphone firmware | Sony Sound Connect | The WH-CH510 is not supported by Sony's *Headphones Connect* / *Sound Connect* app and has no firmware updates. |

## Empirical Root-Cause Capture (Windows ETW)

Using Windows' built-in kernel Bluetooth ETW provider (`Microsoft-Windows-BTH-BTHPORT`, `{8A1F9517-3A8C-4A9E-A018-4F17A200F277}`) with `logman`, we captured the raw HCI/L2CAP/SDP exchange during a **Connected → Power OFF → Power ON** cycle:

### Before `bt-hsp-ag-keeper`
1. On power-on, `WH-CH510` **did** page the PC immediately (`HCI_Connection_Request`), the adapter accepted (`Status = 0x00`), and L2CAP connected to Windows' SDP server (`PSM 0x0001`).
2. `WH-CH510` sent **`SDP_ServiceSearchRequest`** (`0x02`) specifically for **UUID `0x1112`** (`HeadsetAudioGateway` — legacy HSP AG):
   ```text
   02 00 04 00 08 35 03 [19 11 12] 00 44 00
   ```
3. **1 ms later**, Windows 11 replied **`SDP_ServiceSearchResponse`** (`0x03`) with **`TotalServiceRecordCount = 0`**:
   ```text
   03 00 04 00 05 [00 00] [00 00] 00
   ```
   Checking `HKLM:\SYSTEM\CurrentControlSet\Services\BTHPORT\Parameters\Services` confirmed Windows 11 advertises `0x110A` (A2DP Source) and `0x111F` (HFP AG), but **not `0x1112` (HSP AG)**.
4. **4 ms later**, `WH-CH510` closed the L2CAP SDP channel and disconnected with **`Reason 0x13` (`Remote User Terminated Connection`)**, never proceeding to A2DP or HFP. Ten seconds later it retried, received `0` records for `0x1112` again, and gave up.

### After `bt-hsp-ag-keeper`
1. `WH-CH510` paged the PC and queried SDP for `0x1112`.
2. Windows returned **`TotalServiceRecordCount = 1`** pointing to `bt-hsp-ag-keeper`'s RFCOMM channel.
3. `WH-CH510` connected over RFCOMM and sent its HSP/HFP AT handshake (`AT+BRSF`, `AT+CIND`, `AT+CMER`, `AT+CCWA`, `AT+NREC`, `AT+VGS`, `AT+VGM`, `AT+XAPL`, `AT+IPHONEACCEV`). `bt-hsp-ag-keeper` answered `\r\nOK\r\n` to each in <100 ms.
4. **~2 seconds later**, `WH-CH510` opened **AVDTP (`PSM 0x0019` / A2DP Stereo)** and **AVRCP (`PSM 0x0017`)** cleanly — full automatic reconnect in **~3.5 seconds** (even after Windows reboots).

*(Without the `accept()` + `OK` responder, `WH-CH510` still eventually fell back to A2DP, but only after stalling ~20–30 seconds waiting for the HSP channel to time out.)*

## How to Verify If Your Headset Has the Same Issue

In an **Administrator PowerShell** window (with your headset currently connected):

```powershell
logman start BtCheck -p "{8A1F9517-3A8C-4A9E-A018-4F17A200F277}" 0xFFFFFFFFFFFFFFFF 5 -o "$env:TEMP\bth.etl" -ets
# Power your headphones OFF -> wait 3s -> power ON, then wait ~20s
Start-Sleep -Seconds 25
logman stop BtCheck -ets
Get-WinEvent -Path "$env:TEMP\bth.etl" -Oldest | Where-Object { $_.Id -eq 402 } | ForEach-Object {
    "{0:HH:mm:ss.fff} {1}" -f $_.TimeCreated, (($_.Properties | ForEach-Object { $_.Value }) -join " ")
} | Select-String "53 3 25 17 18"
```

If that prints a match (`53 3 25 17 18` = `0x35 0x03 0x19 0x11 0x12`, an SDP search for `0x1112`) immediately followed by `0 0 0 0 0` (`TotalServiceRecordCount = 0`), your headset has the exact same issue and `bt-hsp-ag-keeper` will fix it.
