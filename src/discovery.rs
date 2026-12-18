//! 已连接蓝牙设备枚举。
//!
//! `bthprops.cpl` 在 MinGW 下**没有可链接的导入库**（`-lbthprops.cpl` 会报
//! cannot find），所以改用 `LoadLibrary` + `GetProcAddress` 动态绑定，
//! 既避开链接器，也保持免 SDK 依赖。

use std::ffi::c_void;
use std::sync::OnceLock;

/// SYSTEMTIME
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

/// BLUETOOTH_DEVICE_INFO —— sz_name 必须精确 248 个 u16，
/// 少一个都会让后续字段错位（本文件末尾的单测会校验总大小）。
#[repr(C)]
struct DeviceInfo {
    dw_size: u32,
    address: u64,
    ul_class_of_device: u32,
    f_connected: i32,
    f_remembered: i32,
    f_authenticated: i32,
    st_last_seen: SystemTime,
    st_last_used: SystemTime,
    sz_name: [u16; 248],
}

impl Default for DeviceInfo {
    fn default() -> Self {
        Self {
            dw_size: std::mem::size_of::<DeviceInfo>() as u32,
            address: 0,
            ul_class_of_device: 0,
            f_connected: 0,
            f_remembered: 0,
            f_authenticated: 0,
            st_last_seen: SystemTime::default(),
            st_last_used: SystemTime::default(),
            sz_name: [0; 248],
        }
    }
}

/// BLUETOOTH_DEVICE_SEARCH_PARAMS
#[repr(C)]
struct SearchParams {
    dw_size: u32,
    f_return_authenticated: i32,
    f_return_remembered: i32,
    f_return_unknown: i32,
    f_return_connected: i32,
    f_issue_inquiry: i32,
    c_timeout_multiplier: u8,
    h_radio: *mut c_void,
}

#[repr(C)]
struct DeviceInfoList {
    dw_size: u32,
    c_max_devices: u32,
    c_devices: u32,
    p_devices: *mut DeviceInfo,
}

type FindFirst = unsafe extern "system" fn(*const SearchParams, *mut DeviceInfo) -> *mut c_void;
type FindNext = unsafe extern "system" fn(*mut c_void, *mut DeviceInfo) -> i32;
type FindClose = unsafe extern "system" fn(*mut c_void) -> i32;
type GetDeviceInfo = unsafe extern "system" fn(*mut DeviceInfo) -> u32;
type Enumerate = unsafe extern "system" fn(*mut DeviceInfoList) -> u32;

extern "system" {
    fn LoadLibraryA(name: *const u8) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn GetLastError() -> u32;
    fn CloseHandle(h: *mut c_void) -> i32;
    fn CreateEventA(a: *mut c_void, b: i32, c: i32, d: *const u8) -> *mut c_void;
    fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
}

const ERROR_NO_MORE_ITEMS: u32 = 259;
const ERROR_INVALID_HANDLE: u32 = 6;

struct Api {
    find_first: FindFirst,
    find_next: FindNext,
    find_close: FindClose,
    get_device_info: GetDeviceInfo,
    enumerate: Enumerate,
}

static API: OnceLock<Option<Api>> = OnceLock::new();

fn api() -> Option<&'static Api> {
    API.get_or_init(load_api).as_ref()
}

fn load_api() -> Option<Api> {
    // bthprops.cpl 是控制面板扩展，但导出了完整的蓝牙 API
    let module = unsafe { LoadLibraryA(b"bthprops.cpl\0".as_ptr()) };
    if module.is_null() {
        eprintln!("[bt] 无法加载 bthprops.cpl");
        return None;
    }
    unsafe {
        let find_first = GetProcAddress(module, b"BluetoothFindFirstDevice\0".as_ptr());
        let find_next = GetProcAddress(module, b"BluetoothFindNextDevice\0".as_ptr());
        let find_close = GetProcAddress(module, b"BluetoothFindDeviceClose\0".as_ptr());
        let get_device_info = GetProcAddress(module, b"BluetoothGetDeviceInfo\0".as_ptr());
        let enumerate = GetProcAddress(module, b"BluetoothEnumerateInstalledServices\0".as_ptr());
        if find_first.is_null() || find_next.is_null() || find_close.is_null() {
            eprintln!("[bt] bthprops.cpl 缺少必要导出");
            return None;
        }
        Some(Api {
            find_first: std::mem::transmute(find_first),
            find_next: std::mem::transmute(find_next),
            find_close: std::mem::transmute(find_close),
            get_device_info: std::mem::transmute(get_device_info),
            enumerate: std::mem::transmute(enumerate),
        })
    }
}

/// 一个已连接的经典蓝牙设备。
#[derive(Debug, Clone)]
pub struct ConnectedDevice {
    pub name: String,
    /// MAC 整数形式（与 SOCKADDR_BTH.btAddr 同格式）
    pub address: u64,
}

impl ConnectedDevice {
    pub fn mac_string(&self) -> String {
        let compact = format!("{:012X}", self.address & 0xFFFF_FFFF_FFFF);
        compact
            .as_bytes()
            .chunks(2)
            .map(|c| String::from_utf8_lossy(c).to_string())
            .collect::<Vec<_>>()
            .join(":")
    }
}

/// 枚举当前**已连接**的经典蓝牙设备。
pub fn list_connected() -> Vec<ConnectedDevice> {
    let Some(api) = api() else { return Vec::new() };

    let params = SearchParams {
        dw_size: std::mem::size_of::<SearchParams>() as u32,
        f_return_authenticated: 0,
        f_return_remembered: 0,
        f_return_unknown: 0,
        f_return_connected: 1,
        f_issue_inquiry: 0,
        c_timeout_multiplier: 0,
        h_radio: std::ptr::null_mut(),
    };

    let mut info = DeviceInfo::default();
    let handle = unsafe { (api.find_first)(&params, &mut info) };
    if handle.is_null() {
        let err = unsafe { GetLastError() };
        if err != ERROR_NO_MORE_ITEMS && err != ERROR_INVALID_HANDLE && err != 0 {
            eprintln!("[bt] BluetoothFindFirstDevice 失败: error={err}");
        }
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    loop {
        if info.f_connected != 0 && info.address != 0 && seen.insert(info.address) {
            let len = info
                .sz_name
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.sz_name.len());
            out.push(ConnectedDevice {
                name: String::from_utf16_lossy(&info.sz_name[..len]),
                address: info.address,
            });
        }

        info = DeviceInfo::default();
        let ok = unsafe { (api.find_next)(handle, &mut info) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if err != ERROR_NO_MORE_ITEMS && err != ERROR_INVALID_HANDLE && err != 0 {
                eprintln!("[bt] BluetoothFindNextDevice 失败: error={err}");
            }
            break;
        }
    }

    unsafe { (api.find_close)(handle) };
    out
}

/// 小米耳机的名称特征（国行中文名 / 全球英文名都认）。
pub fn looks_like_xiaomi_earbuds(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("redmi buds")
        || n.contains("xiaomi buds")
        || n.contains("redmi air")
        || n.contains("小米")
        || n.contains("青春版")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_formatting() {
        // 示例地址（非真实设备）
        let d = ConnectedDevice {
            name: "x".into(),
            address: 0xA1B2C3D4E5F6,
        };
        assert_eq!(d.mac_string(), "A1:B2:C3:D4:E5:F6");
    }

    #[test]
    fn earphone_name_matching() {
        assert!(looks_like_xiaomi_earbuds("Redmi Buds 6 青春版"));
        assert!(looks_like_xiaomi_earbuds("Redmi Buds 6 Lite"));
        assert!(!looks_like_xiaomi_earbuds("Xbox Wireless Controller"));
    }

    #[test]
    fn device_info_size_is_stable() {
        // x64 上应为 4+4(pad)+8+4+4+4+4+16+16+496 = 560
        assert_eq!(std::mem::size_of::<DeviceInfo>(), 560);
    }
}
