# 全局手势采集与录制（第一版）

2026-12-19：新增独立手势设置页和 Windows 原生采集线程。此版仅录制与保存轨迹；字符识别、应用绑定和应用启动另行实现。

2026-12-22：已加入 A–Z、0–9 标准单笔轨迹匹配与个人录制校准，当前识别范围及验证见 `features_gesture_recognition.md`；下文保留第一阶段的采集与录制说明。

## 使用

1. 打开设置中的“手势”，开启“轨迹采集”（默认关闭）。
2. 默认快捷键为 `Ctrl+Alt+G`，支持录入或手动修改。必须包含 Ctrl 或 Alt；Windows 键组合、F12 与作为取消键的 Esc 不可用。
3. 在普通桌面应用中按住组合键并移动鼠标绘制单笔轨迹，无需按鼠标键。松开组合中的任意按键结束，Esc 取消。
4. 回到手势设置预览轨迹，输入一个 A–Z 字母或 0–9 数字并保存。小写名称转为大写。每个字符保留一个录制；同名保存替换旧录制。
5. 配置和录制保存在便携配置目录的 `config/gestures.json`；关闭设置窗口或重启程序后仍可查看保存的手势。未保存轨迹仅保留在内存中。

## 技术与变更范围

- `src-tauri/src/gestures/`：独立快捷键注册、按住状态采样、透明原生轨迹、取消及有界轨迹保存。复用现有快捷键解析和原子配置存储，无新增依赖。
- `src/windows/settings/GestureSettings.tsx` 与 `src/ipc/gestures.ts`：开关、快捷键录入、状态、SVG 预览与保存列表；独立于桌面整理和搜索开关。
- `lib.rs` 与设置窗口入口：注册状态、IPC 和生命周期；搜索配置入口补齐与已开启手势快捷键的冲突检查。现有桌面鼠标钩子不参与手势采集。
- 原生透明轨迹不激活窗口；仅采集期间启动计时器与 Esc 钩子。采集结束、取消、显示器变化及退出释放对应资源。
- 每次最多 10 秒、4096 个采样点；过短轨迹不能保存。保存去除屏幕位置并等比缩放，不旋转；每个模板最多 512 点、最多 36 个字符。
- 保存仅接受当前捕获 ID；前端不能提交任意轨迹。写入失败保留当前轨迹和旧设置，可重试；快捷键注册失败保留旧注册。

## 验证与当前限制

- `pnpm build`：TypeScript 与前端构建通过。
- `cargo test --offline --manifest-path src-tauri/Cargo.toml --test launcher_runtime --test embedded_pages -- --test-threads=1`：70 项同源隔离测试及 1 项内嵌页面测试通过，5 项环境相关测试默认忽略。其中包含 11 项手势测试、真实快捷键冲突与释放验证。
- `node scripts/test-launcher-runtime.mjs --gestures`：真实 Wry 设置窗口 / IPC / 状态事件 / 保存 / 重开 / 800px 与 320px 布局通过。该联调使用隔离后端轨迹夹具，不代表真实鼠标输入测试。
- 联调记录：`.smoke-test/launcher-1797688481083/gestures-report.json`，同目录有截图。
- 2026-12-22 本机解锁后，真实输入隔离测试通过：全局快捷键按住采集、松键结束、Esc 取消、录制保存与重新加载、轨迹层不抢前台焦点、退出释放注册均通过。测试使用专用 `Ctrl+Alt+Shift+F24`，避免与用户应用快捷键冲突；未直接测试默认 `Ctrl+Alt+G` 或逐个应用兼容性。
- 实测记录：`.smoke-test/gesture-input-40da5883-506c-4796-9165-040e4571db48/result.json`；完成轨迹为 5 个采样点、262ms，保存名称 C；取消状态未保留新轨迹。
- 锁屏与 UAC 安全桌面不在功能覆盖范围；管理员窗口、独占全屏应用需单独验证。2026-12-19 已交付包内的“真实输入待验证”说明为当时状态，本次仅补验和更新项目验证说明，未修改功能代码或重打试用包。
- 库单元测试 EXE 在此环境启动遇到 `STATUS_ENTRYPOINT_NOT_FOUND`（Wry / Common Controls manifest）；已使用包含相同手势源码和测试的现有隔离测试目标验证，未修改生产链接设置。

实际输入隔离测试（会短暂显示测试窗口并移动本机鼠标，需本机解锁后显式运行）：

```powershell
cargo test --offline --manifest-path src-tauri/Cargo.toml --test launcher_runtime gestures::native::tests::isolated_real_input_captures_release_and_cancels_escape -- --ignored --exact --test-threads=1
```

该测试确认目标属于自身窗口后才发送输入，结束时释放模拟按键、恢复鼠标位置及前台窗口。
