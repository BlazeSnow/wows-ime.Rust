//! 单实例保护：使用与 Tauri `tauri-plugin-single-instance` 相同的命名互斥量，
//! 防止双开 GPUI 或 GPUI 与 Tauri 同时运行覆盖同一个数据库。

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowThreadProcessId, IsWindowVisible, SetForegroundWindow, ShowWindow,
    SW_RESTORE,
};

/// 与 `tauri-plugin-single-instance` 在 Windows 上的互斥量名（`<identifier>-sim`）一致。
pub const SHARED_MUTEX_NAME: &str = "com.blazesnow.wowsime-sim";

pub enum SingleInstance {
    First(SingleInstanceGuard),
    AlreadyRunning,
}

pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.handle);
            let _ = CloseHandle(self.handle);
        }
    }
}

/// 获取命名互斥量；若已被其它进程持有则只关闭本次新建句柄（不 ReleaseMutex）并返回 `AlreadyRunning`。
pub fn acquire(name: &str) -> windows::core::Result<SingleInstance> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let handle = CreateMutexW(None, true, PCWSTR(wide.as_ptr()))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return Ok(SingleInstance::AlreadyRunning);
        }
        Ok(SingleInstance::First(SingleInstanceGuard { handle }))
    }
}

/// 按候选窗口标题（三语 `AppDisplayName`）查找其它进程的可见主窗口并恢复置前。
pub fn activate_existing_window(titles: &[String]) -> bool {
    for title in titles {
        let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let Ok(hwnd) = FindWindowW(PCWSTR::null(), PCWSTR(wide.as_ptr())) else {
                continue;
            };
            if !IsWindowVisible(hwnd).as_bool() {
                continue;
            }
            let mut process_id = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut process_id));
            if process_id == std::process::id() || process_id == 0 {
                continue;
            }
            let _ = ShowWindow(hwnd, SW_RESTORE);
            if SetForegroundWindow(hwnd).as_bool() {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutex_is_exclusive_until_guard_drop() {
        let name = format!(
            "wows-ime-gpui-test-mutex-{}-exclusive",
            std::process::id()
        );
        let first = match acquire(&name).expect("首次创建互斥量应成功") {
            SingleInstance::First(guard) => guard,
            SingleInstance::AlreadyRunning => panic!("首次获取不应返回已有实例"),
        };
        assert!(matches!(
            acquire(&name).expect("第二次打开已存在互斥量应成功返回句柄"),
            SingleInstance::AlreadyRunning
        ));
        drop(first);
        assert!(matches!(
            acquire(&name).expect("guard drop 后重新创建互斥量应成功"),
            SingleInstance::First(_)
        ));
    }
}
