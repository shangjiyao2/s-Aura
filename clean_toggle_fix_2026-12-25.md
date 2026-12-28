# 双击隐藏后无法显示：修复记录

日期：2026-12-25。版本保持 1.2.1。

## 现场与原因

- 当前运行日志只记录 `desktop visibility toggled visible=false restore_icons=false`，没有后续显示请求；后台进程仍正常。
- 原生 `update_regions` 在纯净隐藏时仍注册全部 Explorer 图标的位置。图标虽已不可见，在这些位置双击仍被判断为非空白，无法提交恢复请求。
- 双击入口还读取 `interactive` 穿透样式缓存；样式切换滞后时，即使当前矩形已为空也会拒绝点击。
- 只读窗口检查确认现场的栅栏与 `SysListView32` 已隐藏，`SHELLDLL_DefView` 仍可见。

## 修改范围

- `src-tauri/src/native/mod.rs`：仅在恢复原桌面的状态中保留图标排除区；纯净隐藏清空不可见图标区域。
- `src-tauri/src/desktop/click_through.rs`：双击根据当前矩形和鼠标下方桌面窗口判断，不再由过期的交互缓存否决。
- 保留可见图标、可见栅栏和其他应用的排除逻辑，不修改文件操作、配置契约、排列规则、前端或依赖。

## 验证

- `node scripts/test-clean-toggle.mjs --expect-baseline-failure`：修改前的生产定义复现两个失败用例。结果保存在 `.smoke-test/clean-toggle-baseline/results.txt`。
- `node scripts/test-clean-toggle.mjs`：9 项通过；直接编译生产的隐藏区域处理分支和双击命中表达式，覆盖50轮切换、双屏与150% DPI、隐藏前的图标/栅栏位置、托盘恢复原桌面、过期交互缓存、其他应用与显示器边界。窗口命中和桌面快照使用替身，不发送真实鼠标输入。
- `node scripts/test-visibility-lifecycle.mjs`：7 项通过，包含图标缓存与在途提取结果保留。
- `cargo test --offline --lib`：302 项通过，6 项既有忽略，0 失败。
- `git diff --check`：通过。

构建、更新与真实桌面复验以修复包的回执为准。真实双击复验应覆盖原空白处、隐藏前的图标位置和栅栏位置；最终应恢复显示。

## 已更新与真实桌面检查

- Release 构建、实际内嵌页面测试、修复 EXE 的双屏身份及 Shell 图标隔离诊断通过。
- 用户从托盘退出后，更新原运行目录 dist-portable/s-Aura/；更新前备份旧 EXE 和19份配置并逐项核对哈希。备份目录：dist-portable/upgrade-backup-clean-toggle-20261225-121332/。
- 当前 EXE SHA256：41F254159FCC85CAD8263DCD94E2AEC261585B996D68ADA7D2EC24B25845D0CA。配置、缓存和历史日志沿用原目录。
- 2026-12-25 12:22（Asia/Shanghai）完成两轮真实桌面空白处隐藏/显示。输入前用窗口命中及 UI Automation 确认空白区域；每轮对照日志及两个原生栅栏窗口、Explorer 图标层的实际可见性。四次切换均记录，最终为显示状态。验证工具遇到目标窗口变化时停止输入，鼠标位置在确认未被用户移动时恢复。
- 当前进程正常响应，启动以来没有 ERROR/WARN。启动过程中仅 layout.json 与其自动备份发生运行期更新，其余配置哈希保持一致。
- 真实检查覆盖桌面空白处；隐藏前图标及栅栏位置由同源回归覆盖，尚未在真实桌面逐点检查。
- 更新回执：dist-portable/s-Aura/deployment-receipt.json。实际输入检查脚本和结果：.smoke-test/clean-toggle/verify-live.ps1、live-results.json。
