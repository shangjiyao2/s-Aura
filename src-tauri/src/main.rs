// 任何构建都不带控制台窗口（FIX-012）：debug 版曾被开机自启注册，
// 其控制台被用户关闭会连带杀掉应用；日志统一走 logs/ 文件。
#![windows_subsystem = "windows"]

fn main() {
    if let Some(code)=s_aura_lib::run_shell_image_helper(){std::process::exit(code);}
    if let Some(code)=s_aura_lib::run_shell_image_diagnostic(){std::process::exit(code);}
    if let Some(code)=s_aura_lib::run_display_diagnostic(){std::process::exit(code);}
    s_aura_lib::run()
}
