#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null;
use std::thread;
use std::time::Duration;

const AF_BTH: i32 = 32;
const SOCK_STREAM: i32 = 1;
const BTHPROTO_RFCOMM: i32 = 3;
const NS_BTH: u32 = 16;
const RNRSERVICE_REGISTER: i32 = 0;
const BT_PORT_ANY: u32 = u32::MAX;
const INVALID_SOCKET: usize = usize::MAX;
const ERROR_ALREADY_EXISTS: u32 = 183;

#[repr(C, packed(1))]
#[derive(Clone, Copy)]
struct SockAddrBth {
    af: u16,
    bt_addr: u64,
    service_class_id: [u8; 16],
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
    lp_service_class_id: *const c_void,
    lp_version: *const c_void,
    lpsz_comment: *const u16,
    dw_name_space: u32,
    lp_ns_provider_id: *const c_void,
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
    fn WSAStartup(ver: u16, data: *mut u8) -> i32;
    fn socket(af: i32, sock_type: i32, protocol: i32) -> usize;
    fn bind(s: usize, name: *const SockAddrBth, namelen: i32) -> i32;
    fn listen(s: usize, backlog: i32) -> i32;
    fn accept(s: usize, addr: *mut SockAddrBth, addrlen: *mut i32) -> usize;
    fn recv(s: usize, buf: *mut u8, len: i32, flags: i32) -> i32;
    fn send(s: usize, buf: *const u8, len: i32, flags: i32) -> i32;
    fn getsockname(s: usize, name: *mut SockAddrBth, namelen: *mut i32) -> i32;
    fn closesocket(s: usize) -> i32;
    fn WSASetServiceW(qs: *mut WsaQuerySetW, op: i32, flags: u32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(attrs: *const c_void, initial_owner: i32, name: *const u16) -> *mut c_void;
    fn GetLastError() -> u32;
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Standard Bluetooth SIG SDP record for UUID 0x1112 (HSP Audio Gateway) on `rfcomm_channel`.
fn build_hsp_ag_sdp_record(rfcomm_channel: u8) -> [u8; 43] {
    [
        0x35, 0x29,
        0x09, 0x00, 0x01, 0x35, 0x06, 0x19, 0x11, 0x12, 0x19, 0x12, 0x03,
        0x09, 0x00, 0x04, 0x35, 0x0c, 0x35, 0x03, 0x19, 0x01, 0x00, 0x35, 0x05, 0x19, 0x00, 0x03,
        0x08, rfcomm_channel,
        0x09, 0x00, 0x09, 0x35, 0x08, 0x35, 0x06, 0x19, 0x11, 0x08, 0x09, 0x01, 0x02,
    ]
}

fn register_hsp_ag() -> Option<usize> {
    unsafe {
        let sock = socket(AF_BTH, SOCK_STREAM, BTHPROTO_RFCOMM);
        if sock == INVALID_SOCKET {
            return None;
        }
        let mut sa: SockAddrBth = zeroed();
        sa.af = AF_BTH as u16;
        sa.port = BT_PORT_ANY;
        let mut sa_len = size_of::<SockAddrBth>() as i32;

        if bind(sock, &sa, sa_len) != 0
            || listen(sock, 2) != 0
            || getsockname(sock, &mut sa, &mut sa_len) != 0
        {
            closesocket(sock);
            return None;
        }

        let sdp = build_hsp_ag_sdp_record(sa.port as u8);
        let mut sdp_version = 1u32;
        let mut record_handle = 0u64;

        // BTH_SET_SERVICE (x64): pSdpVersion(8), pRecordHandle(8), fCodService(4), Reserved[5](20), ulRecordLength(4), pRecord[]
        let mut buf = vec![0u8; 44 + sdp.len()];
        buf[0..8].copy_from_slice(&(&mut sdp_version as *mut u32 as u64).to_ne_bytes());
        buf[8..16].copy_from_slice(&(&mut record_handle as *mut u64 as u64).to_ne_bytes());
        buf[40..44].copy_from_slice(&(sdp.len() as u32).to_ne_bytes());
        buf[44..].copy_from_slice(&sdp);

        let mut blob = Blob { cb_size: buf.len() as u32, p_blob_data: buf.as_mut_ptr() };
        let name = to_wide("Headset Audio Gateway");
        let mut qs: WsaQuerySetW = zeroed();
        qs.dw_size = size_of::<WsaQuerySetW>() as u32;
        qs.lpsz_service_instance_name = name.as_ptr();
        qs.dw_name_space = NS_BTH;
        qs.lp_blob = &mut blob;

        if WSASetServiceW(&mut qs, RNRSERVICE_REGISTER, 0) != 0 {
            closesocket(sock);
            return None;
        }
        Some(sock)
    }
}

fn main() {
    let mutex_name = to_wide("Local\\bt-hsp-ag-keeper-0x1112");
    let mutex = unsafe { CreateMutexW(null(), 1, mutex_name.as_ptr()) };
    if mutex.is_null() || unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return;
    }

    let mut wsa = [0u8; 512];
    if unsafe { WSAStartup(0x0202, wsa.as_mut_ptr()) } != 0 {
        return;
    }

    // Retry briefly at Windows login in case Bluetooth is still initializing
    let sock = match (0..30).find_map(|_| {
        register_hsp_ag().or_else(|| {
            thread::sleep(Duration::from_secs(2));
            None
        })
    }) {
        Some(s) => s,
        None => return,
    };

    // Block in kernel accept() (0% CPU) and answer HSP AT commands with OK so WH-CH510
    // finishes HSP in <100 ms and moves straight to A2DP stereo audio (~3.5 s total).
    let ok = b"\r\nOK\r\n";
    let mut rx = [0u8; 256];
    loop {
        let mut peer: SockAddrBth = unsafe { zeroed() };
        let mut len = size_of::<SockAddrBth>() as i32;
        let client = unsafe { accept(sock, &mut peer, &mut len) };
        if client == INVALID_SOCKET {
            thread::sleep(Duration::from_millis(250));
            continue;
        }
        while unsafe { recv(client, rx.as_mut_ptr(), rx.len() as i32, 0) } > 0 {
            unsafe { send(client, ok.as_ptr(), ok.len() as i32, 0) };
        }
        unsafe { closesocket(client) };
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
        assert_eq!(&rec[7..10], &[0x19, 0x11, 0x12]);
        assert_eq!(rec[29], 7);
    }
}
