#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

const AF_BTH: i32 = 32;
const SOCK_STREAM: i32 = 1;
const BTHPROTO_RFCOMM: i32 = 3;
const NS_BTH: u32 = 16;
const RNRSERVICE_REGISTER: i32 = 0;
const RNRSERVICE_DELETE: i32 = 2;
const BT_PORT_ANY: u32 = u32::MAX;
const INVALID_SOCKET: usize = usize::MAX;
const ERROR_ALREADY_EXISTS: u32 = 183;

static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C, packed(1))]
#[derive(Clone, Copy)]
struct SockAddrBth {
    address_family: u16,
    bt_addr: u64,
    service_class_id: Guid,
    port: u32,
}

#[repr(C)]
struct Blob {
    cb_size: u32,
    p_blob_data: *mut u8,
}

#[repr(C)]
struct WsaQuerySetW {
    dw_size: u32,
    lpsz_service_instance_name: *const u16,
    lp_service_class_id: *const Guid,
    lp_version: *const c_void,
    lpsz_comment: *const u16,
    dw_name_space: u32,
    lp_ns_provider_id: *const Guid,
    lpsz_context: *const u16,
    dw_number_of_protocols: u32,
    lpafp_protocols: *const c_void,
    lpsz_query_string: *const u16,
    dw_number_of_cs_addrs: u32,
    lpcsa_buffer: *const c_void,
    dw_output_flags: u32,
    lp_blob: *mut Blob,
}

#[link(name = "ws2_32")]
extern "system" {
    fn WSAStartup(w_version_requested: u16, lp_wsa_data: *mut u8) -> i32;
    fn WSACleanup() -> i32;
    fn socket(af: i32, sock_type: i32, protocol: i32) -> usize;
    fn bind(s: usize, name: *const SockAddrBth, namelen: i32) -> i32;
    fn listen(s: usize, backlog: i32) -> i32;
    fn accept(s: usize, addr: *mut SockAddrBth, addrlen: *mut i32) -> usize;
    fn recv(s: usize, buf: *mut u8, len: i32, flags: i32) -> i32;
    fn send(s: usize, buf: *const u8, len: i32, flags: i32) -> i32;
    fn getsockname(s: usize, name: *mut SockAddrBth, namelen: *mut i32) -> i32;
    fn closesocket(s: usize) -> i32;
    fn WSASetServiceW(lpqs_reg_info: *mut WsaQuerySetW, ess_operation: i32, dw_control_flags: u32) -> i32;
    fn WSAGetLastError() -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(lp_mutex_attributes: *const c_void, b_initial_owner: i32, lp_name: *const u16) -> *mut c_void;
    fn GetLastError() -> u32;
    fn CloseHandle(h_object: *mut c_void) -> i32;
    fn SetConsoleCtrlHandler(handler: Option<extern "system" fn(u32) -> i32>, add: i32) -> i32;
}

extern "system" fn ctrl_handler(_ctrl_type: u32) -> i32 {
    STOP_REQUESTED.store(true, Ordering::SeqCst);
    1
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Builds a standard Bluetooth SIG SDP record for UUID 0x1112 (Headset Audio Gateway)
/// + 0x1203 (Generic Audio) bound to the given RFCOMM channel.
fn build_hsp_ag_sdp_record(rfcomm_channel: u8) -> [u8; 43] {
    [
        0x35, 0x29, // Data Element Sequence (41 bytes)
        // Attr 0x0001 (ServiceClassIDList): 0x1112 (HeadsetAudioGateway), 0x1203 (GenericAudio)
        0x09, 0x00, 0x01, 0x35, 0x06, 0x19, 0x11, 0x12, 0x19, 0x12, 0x03,
        // Attr 0x0004 (ProtocolDescriptorList): L2CAP (0x0100), RFCOMM (0x0003) on rfcomm_channel
        0x09, 0x00, 0x04, 0x35, 0x0c, 0x35, 0x03, 0x19, 0x01, 0x00, 0x35, 0x05, 0x19, 0x00, 0x03,
        0x08, rfcomm_channel,
        // Attr 0x0009 (BluetoothProfileDescriptorList): Headset (0x1108) v1.2
        0x09, 0x00, 0x09, 0x35, 0x08, 0x35, 0x06, 0x19, 0x11, 0x08, 0x09, 0x01, 0x02,
    ]
}

struct SdpRegistration {
    sock: usize,
    rfcomm_channel: u8,
    record_handle: u64,
    // Owned backing allocations kept alive until Drop
    _service_name: Vec<u16>,
    _sdp_version: Box<u32>,
    _record_handle_box: Box<u64>,
    _bth_set_buf: Vec<u8>,
    _blob: Box<Blob>,
    qs: WsaQuerySetW,
}

impl SdpRegistration {
    fn register() -> Result<Self, String> {
        unsafe {
            let sock = socket(AF_BTH, SOCK_STREAM, BTHPROTO_RFCOMM);
            if sock == INVALID_SOCKET {
                return Err(format!("socket(AF_BTH) failed: WSAError {}", WSAGetLastError()));
            }

            let mut sa: SockAddrBth = zeroed();
            sa.address_family = AF_BTH as u16;
            sa.port = BT_PORT_ANY;
            let mut sa_len = size_of::<SockAddrBth>() as i32;

            if bind(sock, &sa, sa_len) != 0 {
                let err = WSAGetLastError();
                closesocket(sock);
                return Err(format!("bind(BT_PORT_ANY) failed: WSAError {err}"));
            }

            if listen(sock, 2) != 0 {
                let err = WSAGetLastError();
                closesocket(sock);
                return Err(format!("listen() failed: WSAError {err}"));
            }

            if getsockname(sock, &mut sa, &mut sa_len) != 0 {
                let err = WSAGetLastError();
                closesocket(sock);
                return Err(format!("getsockname() failed: WSAError {err}"));
            }

            let rfcomm_channel = sa.port as u8;
            let sdp = build_hsp_ag_sdp_record(rfcomm_channel);

            let mut sdp_version = Box::new(1u32); // BTH_SDP_VERSION
            let mut record_handle_box = Box::new(0u64);

            // BTH_SET_SERVICE layout (x64, Pack=1):
            //   0..8   : PULONG pSdpVersion
            //   8..16  : HANDLE *pRecordHandle
            //   16..20 : ULONG fCodService (0)
            //   20..40 : ULONG Reserved[5] (0)
            //   40..44 : ULONG ulRecordLength
            //   44..   : UCHAR pRecord[]
            let mut bth_set_buf = vec![0u8; 44 + sdp.len()];
            let ver_ptr = (&mut *sdp_version as *mut u32) as usize;
            let hdl_ptr = (&mut *record_handle_box as *mut u64) as usize;
            bth_set_buf[0..8].copy_from_slice(&(ver_ptr as u64).to_ne_bytes());
            bth_set_buf[8..16].copy_from_slice(&(hdl_ptr as u64).to_ne_bytes());
            bth_set_buf[40..44].copy_from_slice(&(sdp.len() as u32).to_ne_bytes());
            bth_set_buf[44..].copy_from_slice(&sdp);

            let mut blob = Box::new(Blob {
                cb_size: bth_set_buf.len() as u32,
                p_blob_data: bth_set_buf.as_mut_ptr(),
            });

            let service_name = to_wide("Headset Audio Gateway");
            let mut qs = WsaQuerySetW {
                dw_size: size_of::<WsaQuerySetW>() as u32,
                lpsz_service_instance_name: service_name.as_ptr(),
                lp_service_class_id: null(),
                lp_version: null(),
                lpsz_comment: null(),
                dw_name_space: NS_BTH,
                lp_ns_provider_id: null(),
                lpsz_context: null(),
                dw_number_of_protocols: 0,
                lpafp_protocols: null(),
                lpsz_query_string: null(),
                dw_number_of_cs_addrs: 0,
                lpcsa_buffer: null(),
                dw_output_flags: 0,
                lp_blob: &mut *blob as *mut Blob,
            };

            if WSASetServiceW(&mut qs, RNRSERVICE_REGISTER, 0) != 0 {
                let err = WSAGetLastError();
                closesocket(sock);
                return Err(format!("WSASetServiceW(REGISTER) failed: WSAError {err}"));
            }

            let record_handle = *record_handle_box;
            Ok(Self {
                sock,
                rfcomm_channel,
                record_handle,
                _service_name: service_name,
                _sdp_version: sdp_version,
                _record_handle_box: record_handle_box,
                _bth_set_buf: bth_set_buf,
                _blob: blob,
                qs,
            })
        }
    }
}

impl Drop for SdpRegistration {
    fn drop(&mut self) {
        unsafe {
            WSASetServiceW(&mut self.qs, RNRSERVICE_DELETE, 0);
            closesocket(self.sock);
        }
    }
}

fn main() {
    let self_test = std::env::args().any(|a| a == "--self-test");

    // Ensure only one instance runs per user session
    let mutex_name = to_wide("Local\\bt-hsp-ag-keeper-0x1112");
    let mutex = unsafe { CreateMutexW(null(), 1, mutex_name.as_ptr()) };
    if mutex.is_null() {
        eprintln!("CreateMutexW failed");
        std::process::exit(1);
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        eprintln!("bt-hsp-ag-keeper is already running.");
        unsafe { CloseHandle(mutex) };
        return;
    }

    unsafe {
        SetConsoleCtrlHandler(Some(ctrl_handler), 1);
    }

    let mut wsa_data = [0u8; 512];
    if unsafe { WSAStartup(0x0202, wsa_data.as_mut_ptr()) } != 0 {
        eprintln!("WSAStartup failed");
        unsafe { CloseHandle(mutex) };
        std::process::exit(1);
    }

    // Retry briefly on login in case the Bluetooth radio/service is still initializing
    let max_attempts = if self_test { 1 } else { 30 };
    let mut reg: Option<SdpRegistration> = None;
    for attempt in 1..=max_attempts {
        match SdpRegistration::register() {
            Ok(r) => {
                eprintln!(
                    "Advertising Bluetooth SDP 0x1112 (HSP AG) on RFCOMM ch {} (handle 0x{:X})",
                    r.rfcomm_channel, r.record_handle
                );
                reg = Some(r);
                break;
            }
            Err(e) => {
                eprintln!("Attempt {attempt}/{max_attempts}: {e}");
                if attempt < max_attempts && !STOP_REQUESTED.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_secs(2));
                }
            }
        }
    }

    if let Some(active_reg) = reg {
        if self_test {
            thread::sleep(Duration::from_millis(500));
            eprintln!("Self-test passed; unregistering cleanly.");
        } else {
            // Block in kernel accept() at 0.00% CPU until the headset connects to HSP AG (0x1112).
            // Reply "\r\nOK\r\n" to any HSP AT command so the headset completes HSP immediately
            // and proceeds straight to A2DP stereo audio without timing out.
            let ok_reply = b"\r\nOK\r\n";
            while !STOP_REQUESTED.load(Ordering::SeqCst) {
                let mut peer: SockAddrBth = unsafe { zeroed() };
                let mut peer_len = size_of::<SockAddrBth>() as i32;
                let client = unsafe { accept(active_reg.sock, &mut peer, &mut peer_len) };
                if client == INVALID_SOCKET {
                    if STOP_REQUESTED.load(Ordering::SeqCst) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(250));
                    continue;
                }
                let peer_addr = peer.bt_addr;
                eprintln!("HSP AG client connected: {:012X}", peer_addr);
                let mut buf = [0u8; 256];
                loop {
                    let n = unsafe { recv(client, buf.as_mut_ptr(), buf.len() as i32, 0) };
                    if n <= 0 {
                        break;
                    }
                    if cfg!(debug_assertions) {
                        let cmd = String::from_utf8_lossy(&buf[..n as usize]);
                        eprintln!("  RX ({n}B): {:?}", cmd);
                    }
                    unsafe {
                        send(client, ok_reply.as_ptr(), ok_reply.len() as i32, 0);
                    }
                }
                unsafe { closesocket(client) };
                eprintln!("HSP AG client disconnected: {:012X}", peer_addr);
            }
            eprintln!("Shutting down cleanly.");
        }
        // active_reg drops here -> RNRSERVICE_DELETE + closesocket
    } else {
        unsafe {
            WSACleanup();
            CloseHandle(mutex);
        }
        std::process::exit(1);
    }

    unsafe {
        WSACleanup();
        CloseHandle(mutex);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win32_struct_sizes_match_x64_abi() {
        assert_eq!(size_of::<SockAddrBth>(), 30);
        assert_eq!(size_of::<Blob>(), 16);
        assert_eq!(size_of::<WsaQuerySetW>(), 120);
    }

    #[test]
    fn sdp_record_contains_hsp_ag_uuid_and_channel() {
        let rec = build_hsp_ag_sdp_record(7);
        assert_eq!(rec[0], 0x35);
        assert_eq!(rec[1] as usize, rec.len() - 2);
        // 0x19 0x11 0x12 = 16-bit UUID 0x1112 (HeadsetAudioGateway)
        assert_eq!(&rec[7..10], &[0x19, 0x11, 0x12]);
        // RFCOMM channel byte
        assert_eq!(rec[29], 7);
    }
}
