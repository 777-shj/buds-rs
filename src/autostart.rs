//! 开机自启：读写 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 下的 `buds-rs` 值。
//!
//! 只写当前用户的 Run 键，不需要管理员权限；值就是当前 exe 的完整路径（带引号，防空格）。
//! 卸载/关闭自启 = 删除该值。状态以注册表实际内容为准，不缓存。

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "buds-rs";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_run(key_access: u32) -> Option<HKEY> {
    let subkey = wide(RUN_KEY);
    let mut hkey = HKEY::default();
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            windows::Win32::System::Registry::REG_SAM_FLAGS(key_access),
            &mut hkey,
        )
    };
    if rc == ERROR_SUCCESS {
        Some(hkey)
    } else {
        None
    }
}

/// 读取自启状态：`Some(路径)` 表示已开启（值为注册的命令行），`None` 表示未开启。
pub fn current() -> Option<String> {
    let hkey = open_run(KEY_QUERY_VALUE.0)?;
    let name = wide(VALUE_NAME);
    let mut data_type = windows::Win32::System::Registry::REG_VALUE_TYPE::default();
    let mut size: u32 = 0;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut data_type),
            None,
            Some(&mut size),
        )
    };
    if rc != ERROR_SUCCESS || size == 0 {
        unsafe { let _ = RegCloseKey(hkey); }
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut data_type),
            Some(buf.as_mut_ptr()),
            Some(&mut size),
        )
    };
    unsafe { let _ = RegCloseKey(hkey); }
    if rc != ERROR_SUCCESS {
        return None;
    }
    // UTF-16LE，去掉末尾 NUL
    let u16s: Vec<u16> = buf
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&c| c != 0)
        .collect();
    Some(String::from_utf16_lossy(&u16s))
}

/// 是否已开启自启。
pub fn is_enabled() -> bool {
    current().is_some()
}

/// 当前 exe 的路径（带引号）。如果拿不到路径，返回 None。
fn current_exe_quoted() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\"", exe.display()))
}

/// 开启自启：写入注册表 Run 项（当前 exe 路径）。
pub fn enable() -> Result<(), String> {
    let cmd = current_exe_quoted().ok_or_else(|| "无法获取程序路径".to_string())?;
    let hkey = open_run(KEY_SET_VALUE.0).ok_or_else(|| "无法打开注册表 Run 键".to_string())?;
    let name = wide(VALUE_NAME);
    let data = wide(&cmd);
    let bytes: &[u8] = unsafe {
        std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2)
    };
    let rc = unsafe {
        RegSetValueExW(hkey, PCWSTR(name.as_ptr()), 0, REG_SZ, Some(bytes))
    };
    unsafe { let _ = RegCloseKey(hkey); }
    if rc == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("写入注册表失败（错误码 {}）", rc.0))
    }
}

/// 关闭自启：删除注册表 Run 项。
pub fn disable() -> Result<(), String> {
    let hkey = open_run(KEY_SET_VALUE.0).ok_or_else(|| "无法打开注册表 Run 键".to_string())?;
    let name = wide(VALUE_NAME);
    let rc = unsafe { RegDeleteValueW(hkey, PCWSTR(name.as_ptr())) };
    unsafe { let _ = RegCloseKey(hkey); }
    if rc == ERROR_SUCCESS || rc.0 == 2 /* ERROR_FILE_NOT_FOUND：本来就没有 */ {
        Ok(())
    } else {
        Err(format!("删除注册表项失败（错误码 {}）", rc.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_is_nul_terminated() {
        let w = wide("abc");
        assert_eq!(w, vec![97, 98, 99, 0]);
    }
}
