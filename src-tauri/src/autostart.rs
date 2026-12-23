//! 开机自启（T5-4，需求 P0-6 / R3）：HKCU Run 键——便携版唯一允许的注册表写入。

use windows::core::w;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyW, RegDeleteValueW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, REG_SZ,
};

const VALUE_NAME: ::windows::core::PCWSTR = w!("s-Aura");

pub fn set_autostart(enable: bool) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        let status = RegCreateKeyW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            &mut key,
        );
        if status.is_err() {
            return Err(format!("open Run key failed: {status:?}"));
        }
        let result = if enable {
            let exe = std::env::current_exe()
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .to_string();
            let quoted = format!("\"{exe}\"");
            let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            let st = RegSetValueExW(key, VALUE_NAME, None, REG_SZ, Some(bytes));
            if st.is_err() {
                Err(format!("set value failed: {st:?}"))
            } else {
                Ok(())
            }
        } else {
            let st = RegDeleteValueW(key, VALUE_NAME);
            // 值不存在也视为成功
            if st.is_err() && st.0 != 2 {
                Err(format!("delete value failed: {st:?}"))
            } else {
                Ok(())
            }
        };
        let _ = RegCloseKey(key);
        result
    }
}
