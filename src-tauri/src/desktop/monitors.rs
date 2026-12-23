//! 屏幕身份独立于分辨率；优先采用 Windows 设备接口路径，保留旧指纹供迁移。
use crate::config::topology::Screen;
use windows::core::{BOOL, HSTRING};
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Graphics::Gdi::{
    EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, DISPLAY_DEVICEW, HDC, HMONITOR,
    MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

pub(crate) fn capture() -> Result<Vec<Screen>, String> {
    unsafe extern "system" fn callback(
        h: HMONITOR,
        _: HDC,
        _: *mut windows::Win32::Foundation::RECT,
        data: LPARAM,
    ) -> BOOL {
        (*(data.0 as *mut Vec<HMONITOR>)).push(h);
        true.into()
    }
    let mut monitors = Vec::<HMONITOR>::new();
    if !unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(callback),
            LPARAM(&mut monitors as *mut _ as isize),
        )
    }
    .as_bool()
    {
        return Err("Monitor enumeration failed".into());
    }
    let mut screens = Vec::new();
    for monitor in monitors {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of_val(&info) as u32;
        if !unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) }.as_bool() {
            return Err("Monitor information unavailable".into());
        }
        let name = utf16(&info.szDevice);
        let mut device = DISPLAY_DEVICEW::default();
        device.cb = std::mem::size_of_val(&device) as u32;
        let found =
            unsafe { EnumDisplayDevicesW(&HSTRING::from(&name), 0, &mut device, 1) }.as_bool();
        let interface = if found {
            utf16(&device.DeviceID)
        } else {
            String::new()
        };
        let id = hardware_identity(&interface).unwrap_or_else(|| {
            if interface.is_empty() {
                format!("display:{}", name.to_lowercase())
            } else {
                format!("device:{}", interface.to_lowercase())
            }
        });
        let mut dx = 96;
        let mut dy = 96;
        unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) }
            .map_err(|e| e.to_string())?;
        let scale = dx as f64 / 96.;
        let r = info.monitorInfo.rcWork;
        let full = info.monitorInfo.rcMonitor;
        screens.push(Screen {
            id,
            legacy: format!(
                "{name}|{}x{}",
                full.right - full.left,
                full.bottom - full.top
            ),
            width: (r.right - r.left) as f64 / scale,
            height: (r.bottom - r.top) as f64 / scale,
            scale,
            x: r.left,
            y: r.top,
            primary: info.monitorInfo.dwFlags & 1 != 0,
        });
    }
    super::super::config::topology::key(&screens)?;
    screens.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(screens)
}
fn utf16(value: &[u16]) -> String {
    String::from_utf16_lossy(&value[..value.iter().position(|c| *c == 0).unwrap_or(value.len())])
}

fn hardware_identity(interface: &str) -> Option<String> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY};
    let parts: Vec<_> = interface.split('#').collect();
    if parts.len() < 3 {
        return None;
    }
    let path = format!(
        r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{}\{}\Device Parameters",
        parts[1], parts[2]
    );
    let mut bytes = [0u8; 512];
    let mut size = bytes.len() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(path),
            &HSTRING::from("EDID"),
            RRF_RT_REG_BINARY,
            None,
            Some(bytes.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if result.0 != 0 || size < 128 {
        return None;
    }
    edid_identity(&bytes[..size.min(512) as usize])
}

fn edid_identity(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 128
        || bytes[..8] != [0, 255, 255, 255, 255, 255, 255, 0]
        || bytes[..128].iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != 0
    {
        return None;
    }
    let serial = u32::from_le_bytes(bytes[12..16].try_into().ok()?);
    let serial = if serial != 0 && serial != u32::MAX {
        serial.to_string()
    } else {
        bytes[54..126]
            .chunks_exact(18)
            .find(|d| d[..3] == [0, 0, 0] && d[3] == 0xff)
            .map(|d| String::from_utf8_lossy(&d[5..18]).trim().to_string())
            .filter(|s| !s.is_empty())?
    };
    Some(format!(
        "edid:{:02x}{:02x}:{:02x}{:02x}:{}",
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        serial.to_lowercase()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn edid(serial: u32) -> Vec<u8> {
        let mut b = vec![0; 128];
        b[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        b[8] = 0x10;
        b[10] = 0x20;
        b[12..16].copy_from_slice(&serial.to_le_bytes());
        b[127] = 0u8.wrapping_sub(b[..127].iter().fold(0u8, |s, b| s.wrapping_add(*b)));
        b
    }
    #[test]
    fn serial_distinguishes_identical_monitor_models() {
        assert_ne!(edid_identity(&edid(123)), edid_identity(&edid(124)));
    }
    #[test]
    fn missing_or_corrupt_serial_does_not_claim_hardware_identity() {
        assert!(edid_identity(&edid(0)).is_none());
        let mut b = edid(123);
        b[20] = 1;
        assert!(edid_identity(&b).is_none());
    }
}
