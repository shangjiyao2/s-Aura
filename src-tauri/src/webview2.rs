//! WebView2 Runtime 检测（需求 4.2：Win10 缺失时引导安装，唯一允许的引导安装行为）。

use windows::core::w;
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_ICONWARNING, MB_YESNO,
};

const DOWNLOAD_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

/// WebView2 Evergreen Runtime 安装检测（官方推荐的注册表探测方式）。
pub fn is_installed() -> bool {
    let subkeys = [
        w!("SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"),
        w!("SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"),
    ];
    for hive in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        for subkey in subkeys {
            let mut size: u32 = 0;
            let status = unsafe {
                RegGetValueW(
                    hive,
                    subkey,
                    w!("pv"),
                    RRF_RT_REG_SZ,
                    None,
                    None,
                    Some(&mut size),
                )
            };
            if status.is_ok() && size > 2 {
                return true;
            }
        }
    }
    false
}

/// 弹窗询问并打开官方下载页。返回 true 表示用户选择了去安装。
pub fn prompt_install() -> bool {
    let choice = unsafe {
        MessageBoxW(
            None,
            w!("s-Aura 需要 Microsoft WebView2 运行时（Windows 11 自带；Windows 10 可能缺失）。\n是否打开官方下载页面安装？\n\ns-Aura requires the Microsoft WebView2 Runtime.\nOpen the official download page?"),
            w!("s-Aura"),
            MB_YESNO | MB_ICONWARNING,
        )
    };
    if choice == IDYES {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", DOWNLOAD_URL])
            .spawn();
        return true;
    }
    false
}
