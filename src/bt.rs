//! Windows 蓝牙层：Winsock SDP 查 RFCOMM 通道 + RFCOMM socket 通信。
//!
//! 全部用 `ws2_32` 原生 API，不依赖 PowerShell / Add-Type（本机 Add-Type 被拒）。
//! 协议常量与连接方式来自 2026-11-20 实测：FD2D 服务、通道 29、无需认证。

use std::ffi::c_void;
use std::io;
use std::mem::size_of;

use windows::Win32::Devices::Bluetooth::{AF_BTH, BTHPROTO_RFCOMM};
use windows::Win32::Networking::WinSock::{
    closesocket, connect, recv, send, setsockopt, socket, WSAStartup, SOCKADDR, SOCKET,
    SEND_RECV_FLAGS, SO_RCVTIMEO, SOL_SOCKET, SOCK_STREAM, WSADATA,
};

/// 小米私有命令通道（MIUI SPP）。
pub const SERVICE_FD2D: u128 = 0x0000_fd2d_0000_1000_8000_0080_5f9b_34fb;
/// 标准 SPP。
pub const SERVICE_SPP: u128 = 0x0000_1101_0000_1000_8000_0080_5f9b_34fb;

const _AF_BTH_U16: u16 = 32;
const NS_BTH: u32 = 16;
const BTHPROTO_RFCOMM_I32: i32 = 3;
const LUP_RETURN_ADDR: u32 = 0x0100;
const LUP_FLUSHCACHE: u32 = 0x1000;
const WSAEINVAL_I32: i32 = 10022;

/// 与 Win32 `SOCKADDR_BTH` 内存布局严格一致：**必须 packed**。
///
/// 不 packed 时 Rust 会在 u16 后填充 2 字节、u64 后再填充，结构体变 32 字节，
/// 而 Windows 期望 30 字节（family(2) + addr(8) + serviceClassId(16) + port(4)）。
/// 之前 SDP 一直查不到服务，根因就是这里（2026-11-27 实测修正）。
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct SockaddrBth {
    address_family: u16,
    bt_addr: u64,
    service_class_id: [u8; 16],
    port: u32,
}

#[repr(C)]
struct SocketAddress {
    lp_sockaddr: *mut c_void,
    i_sockaddr_length: i32,
}

#[repr(C)]
struct CsaddrInfo {
    local_addr: SocketAddress,
    remote_addr: SocketAddress,
    i_socket_type: i32,
    i_protocol: i32,
}

#[repr(C)]
struct WsaQuerySetW {
    dw_size: u32,
    lpsz_service_instance_name: *mut u16,
    lp_service_class_id: *mut c_void,
    lp_version: *mut c_void,
    lpsz_comment: *mut u16,
    dw_name_space: u32,
    lp_ns_provider_id: *mut c_void,
    lpsz_context: *mut u16,
    dw_number_of_protocols: u32,
    lpafp_protocols: *mut c_void,
    lpsz_query_string: *mut u16,
    dw_number_of_cs_addrs: u32,
    lpcsa_buffer: *mut c_void,
    dw_output_flags: u32,
    lp_blob: *mut c_void,
}

#[link(name = "ws2_32")]
extern "system" {
    fn WSALookupServiceBeginW(
        query: *mut WsaQuerySetW,
        flags: u32,
        handle: *mut *mut c_void,
    ) -> i32;
    fn WSALookupServiceNextW(
        handle: *mut c_void,
        flags: u32,
        size: *mut u32,
        result: *mut c_void,
    ) -> i32;
    fn WSALookupServiceEnd(handle: *mut c_void) -> i32;
    fn WSAGetLastError() -> i32;
    fn WSAAddressToStringW(
        lpsa_address: *mut SockaddrBth,
        dw_address_length: u32,
        lp_protocol_info: *mut c_void,
        lpsz_address_string: *mut u16,
        lpdw_address_string_length: *mut u32,
    ) -> i32;
}

/// 全局 WSA 初始化 —— **进程内只做一次，且永不 cleanup**。
///
/// 之前的 RAII 写法在每个函数返回时调用 WSACleanup，导致：
/// SDP 查完 → cleanup → 建连 → cleanup → recv 时报 10093
/// （"应用程序没有调用 WSAStartup"）。Winsock 是进程级状态，
/// 一旦有其他句柄存活就不能清理，故改为 OnceLock 常驻。
static WSA_READY: std::sync::OnceLock<Result<(), i32>> = std::sync::OnceLock::new();

fn wsa_init() -> io::Result<()> {
    let result = WSA_READY.get_or_init(|| {
        let mut data = WSADATA::default();
        let rc = unsafe { WSAStartup(0x202, &mut data) };
        if rc == 0 {
            Ok(())
        } else {
            Err(rc)
        }
    });
    match result {
        Ok(()) => Ok(()),
        Err(code) => Err(io::Error::from_raw_os_error(*code)),
    }
}

/// 把 "A1:B2:C3:D4:E5:F6" 解析成蓝牙地址整数。
pub fn parse_mac(s: &str) -> Option<u64> {
    let clean: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if clean.len() != 12 {
        return None;
    }
    u64::from_str_radix(&clean, 16).ok()
}

/// 把 128 位 UUID 转成 Windows GUID 的内存布局（等同 Python uuid.bytes_le）。
///
/// GUID = { Data1: u32, Data2: u16, Data3: u16, Data4: [u8; 8] }，
/// 前三段按 little-endian 存放，后 8 字节原样。
fn uuid_to_guid_bytes(uuid: u128) -> [u8; 16] {
    let mut b = uuid.to_be_bytes(); // 网络序：Data1||Data2||Data3||Data4
    b[0..4].reverse(); // Data1 -> LE
    b[4..6].reverse(); // Data2 -> LE
    b[6..8].reverse(); // Data3 -> LE
    b
}

/// 查某个服务 UUID 的 RFCOMM 通道号。返回 None 表示该服务不存在。
pub fn resolve_rfcomm_channel(mac: u64, service_uuid: u128) -> io::Result<Option<u8>> {
    wsa_init()?;

    // 构造对端地址字符串（WSAAddressToStringW 需要）
    let peer = SockaddrBth {
        address_family: _AF_BTH_U16,
        bt_addr: mac,
        service_class_id: [0; 16],
        port: 0,
    };

    // GUID 序列化：Windows 的 GUID 结构是 {u32, u16, u16, [u8;8]}，
    // 前三段在内存里是 little-endian。Python 的 uuid.bytes_le 正是这个布局。
    // 之前手工反转前 8 字节的做法会得到错误 GUID，导致 SDP 查不到服务。
    let mut guid_bytes = uuid_to_guid_bytes(service_uuid);

    // SDP 查询必须带对端地址上下文（lpszContext），否则枚举不到该设备的服务。
    // 用 WSAAddressToStringW 把 SOCKADDR_BTH 转成 "XX:XX:..:00" 形式的字符串。
    let mut context_buf = [0u16; 128];
    let mut context_len: u32 = 128;
    {
        let mut peer_mut = peer;
        let rc = unsafe {
            WSAAddressToStringW(
                &mut peer_mut,
                size_of::<SockaddrBth>() as u32,
                std::ptr::null_mut(),
                context_buf.as_mut_ptr(),
                &mut context_len,
            )
        };
        if rc != 0 {
            let err = unsafe { WSAGetLastError() };
            return Err(io::Error::from_raw_os_error(err));
        }
    }

    let mut query = WsaQuerySetW {
        dw_size: size_of::<WsaQuerySetW>() as u32,
        lpsz_service_instance_name: std::ptr::null_mut(),
        lp_service_class_id: guid_bytes.as_mut_ptr() as *mut c_void,
        lp_version: std::ptr::null_mut(),
        lpsz_comment: std::ptr::null_mut(),
        dw_name_space: NS_BTH,
        lp_ns_provider_id: std::ptr::null_mut(),
        lpsz_context: context_buf.as_mut_ptr(),
        dw_number_of_protocols: 0,
        lpafp_protocols: std::ptr::null_mut(),
        lpsz_query_string: std::ptr::null_mut(),
        dw_number_of_cs_addrs: 0,
        lpcsa_buffer: std::ptr::null_mut(),
        dw_output_flags: 0,
        lp_blob: std::ptr::null_mut(),
    };

    let mut handle: *mut c_void = std::ptr::null_mut();
    let rc = unsafe { WSALookupServiceBeginW(&mut query, LUP_FLUSHCACHE, &mut handle) };
    if rc != 0 {
        let err = unsafe { WSAGetLastError() };
        // 10108 / 10110 / 10102 = 无数据/无服务，不算错误
        if matches!(err, 10108 | 10110 | 10102 | WSAEINVAL_I32) {
            return Ok(None);
        }
        return Err(io::Error::from_raw_os_error(err));
    }

    let result = (|| -> io::Result<Option<u8>> {
        let mut capacity: u32 = 4096;
        loop {
            let mut buf = vec![0u8; capacity as usize];
            // 第一个 DWORD 必须是结构体大小
            unsafe {
                std::ptr::write_unaligned(
                    buf.as_mut_ptr() as *mut u32,
                    size_of::<WsaQuerySetW>() as u32,
                );
            }
            let mut size = capacity;
            let rc = unsafe {
                WSALookupServiceNextW(
                    handle,
                    LUP_RETURN_ADDR,
                    &mut size,
                    buf.as_mut_ptr() as *mut c_void,
                )
            };
            if rc != 0 {
                let err = unsafe { WSAGetLastError() };
                // 10014 = WSAEFAULT，缓冲不够
                if err == 10014 && size > capacity && size <= 1_048_576 {
                    capacity = size;
                    continue;
                }
                if matches!(err, 10108 | 10110 | 10102) {
                    return Ok(None);
                }
                return Err(io::Error::from_raw_os_error(err));
            }

            let qs = unsafe { &*(buf.as_ptr() as *const WsaQuerySetW) };
            if qs.dw_number_of_cs_addrs == 0 || qs.lpcsa_buffer.is_null() {
                continue;
            }
            let infos = unsafe {
                std::slice::from_raw_parts(
                    qs.lpcsa_buffer as *const CsaddrInfo,
                    qs.dw_number_of_cs_addrs as usize,
                )
            };
            for info in infos {
                if info.i_protocol != BTHPROTO_RFCOMM_I32 {
                    continue;
                }
                for addr in [&info.remote_addr, &info.local_addr] {
                    if addr.lp_sockaddr.is_null() {
                        continue;
                    }
                    if (addr.i_sockaddr_length as usize) < size_of::<SockaddrBth>() {
                        continue;
                    }
                    let ep = unsafe { &*(addr.lp_sockaddr as *const SockaddrBth) };
                    // packed 结构体不能取字段引用，先复制到局部变量
                    let ep_family = ep.address_family;
                    let ep_addr = ep.bt_addr;
                    let ep_port = ep.port;
                    if ep_family == _AF_BTH_U16 && ep_addr == mac && (1..=30).contains(&ep_port) {
                        return Ok(Some(ep_port as u8));
                    }
                }
            }
        }
    })();

    unsafe { WSALookupServiceEnd(handle) };
    result
}

/// 一条已建立的 RFCOMM 连接。
pub struct Rfcomm {
    sock: SOCKET,
}

// SOCKET 是 usize 包装，Send 是安全的：每个连接独立。
unsafe impl Send for Rfcomm {}

impl Rfcomm {
    /// 连接指定 MAC 的指定 RFCOMM 通道。
    pub fn connect(mac: u64, channel: u8) -> io::Result<Self> {
        wsa_init()?;
        // windows 0.58 的 socket() 返回 Result<SOCKET, Error>
        let sock = unsafe {
            socket(AF_BTH as i32, SOCK_STREAM, BTHPROTO_RFCOMM as i32)
        }
        .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;

        let addr = SockaddrBth {
            address_family: _AF_BTH_U16,
            bt_addr: mac,
            service_class_id: [0; 16],
            port: channel as u32,
        };

        // connect 直接返回 i32（0 = 成功），不是 Result
        let rc = unsafe {
            connect(
                sock,
                &addr as *const SockaddrBth as *const SOCKADDR,
                size_of::<SockaddrBth>() as i32,
            )
        };
        if rc != 0 {
            let err = io::Error::last_os_error();
            unsafe { closesocket(sock) };
            return Err(err);
        }

        // 给阻塞 recv 加 250ms 超时：后台线程会周期性醒来检查 UI 指令队列
        // （降噪切换 / 刷新），否则耳机不主动发包时指令会一直排队不执行。
        // 失败不致命 —— 最坏情况退回原来的无限阻塞行为。
        let conn = Self { sock };
        if let Err(e) = conn.set_recv_timeout(250) {
            eprintln!("[bt] 设置 recv 超时失败（忽略）: {e}");
        }
        Ok(conn)
    }

    pub fn send_all(&self, data: &[u8]) -> io::Result<()> {
        let mut sent = 0usize;
        while sent < data.len() {
            let chunk = &data[sent..];
            let n = unsafe {
                send(self.sock, chunk, SEND_RECV_FLAGS(0))
            };
            if n <= 0 {
                return Err(io::Error::last_os_error());
            }
            sent += n as usize;
        }
        Ok(())
    }

    /// 阻塞读，返回读到的字节数；0 表示对端关闭。
    ///
    /// 若之前用 `set_recv_timeout` 设过超时，超时会返回
    /// `Err(io::Error::from_raw_os_error(10060))`（WSAETIMEDOUT），
    /// 调用方应当把它当成「暂时没数据」而不是断开连接。
    pub fn recv(&self, buf: &mut [u8]) -> io::Result<usize> {
        let n = unsafe { recv(self.sock, buf, SEND_RECV_FLAGS(0)) };
        if n < 0 {
            // Winsock 的错误码在 WSAGetLastError 里取，比 GetLastError 稳。
            let code = unsafe { WSAGetLastError() };
            return Err(io::Error::from_raw_os_error(code));
        }
        Ok(n as usize)
    }

    /// 设置阻塞接收超时（毫秒）。设为 0 表示恢复无限阻塞。
    ///
    /// ⚠️ Windows 的 `SO_RCVTIMEO` 接收的是 **DWORD 毫秒值**，
    /// 不是 POSIX 那套 `struct timeval`（秒 + 微秒）。
    pub fn set_recv_timeout(&self, ms: u32) -> io::Result<()> {
        let rc = unsafe {
            setsockopt(
                self.sock,
                SOL_SOCKET,
                SO_RCVTIMEO,
                Some(&ms.to_ne_bytes()),
            )
        };
        if rc != 0 {
            let code = unsafe { WSAGetLastError() };
            return Err(io::Error::from_raw_os_error(code));
        }
        Ok(())
    }
}

impl Drop for Rfcomm {
    fn drop(&mut self) {
        unsafe { closesocket(self.sock) };
    }
}

/// 枚举已连接的蓝牙设备。用 BluetoothGetDeviceInfo 需要遍历 radio，
/// 这里走更简单的路子：让调用方传入已知 MAC（从配置读），
/// 或者尝试用 Windows 的已知设备列表。
pub fn quick_probe(mac: u64) -> io::Result<u8> {
    resolve_rfcomm_channel(mac, SERVICE_FD2D)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "FD2D service not found"))
}
