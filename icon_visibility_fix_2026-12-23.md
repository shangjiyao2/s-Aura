# 双击隐藏/显示后图标丢失：排查与修复

日期：2026-12-23。基线提交：`c5c6beb250d857c991c971ba072c9d547e879bcd`。

## 原因与影响

1. **P1：Explorer 显隐竞态。** 当前运行配置为 `autoArrange: false`。旧版 `tray::toggle_impl` 先投递原生显隐事件，再从独立线程切换 Explorer。原生 UI 同时在重绘后恢复未归栏图标；两线程交错时，栅栏已显示而 Explorer 图标层被随后隐藏。双击每次启动独立线程，独立读取/写入 `FENCES_VISIBLE` 还会丢失快速连续切换。
2. **P1：临时隐藏清空图标缓存。** `fetch_missing_icons` 在隐藏时生成空的 wanted 集合，清空 raw/GPU 图标；隐藏期间到达的提取结果也因 wanted 不匹配被拒绝。恢复需重新提取全部图标，容易出现大量空白或迟迟不恢复的图标。原逻辑已在隔离测试中复现。
3. **P2：裁剪缓存短路遗漏可见性确认。** `show_native` 在裁剪参数不变时直接返回，未确认 Explorer 图标层当前是否可见。

以上路径操作显示状态与内存缓存，不执行桌面文件删除；本次修复未移动或删除真实桌面文件。

## 修改范围

- `src-tauri/src/tray.rs`：原生模式仅投递切换意图，不从第二条线程操作 Explorer；关闭桌面功能时也由原生 Settings 处理恢复。
- `src-tauri/src/native/visibility.rs`：UI 线程串行消费切换，区分双击纯净隐藏和托盘恢复原桌面；自动/手动排列恢复各自对应的图标层。
- `src-tauri/src/native/mod.rs`：按同一显隐状态同步栅栏与 Explorer；隐藏时跳过重绘和缓存清理；保留有效在途结果，完成结果仍执行 epoch/version 校验及 raw 缓存硬预算。
- `src-tauri/src/desktop/icons_layer.rs`：裁剪不变时仍独立确认并恢复 Explorer 可见性。

保持现有 Rust/Tauri/React 技术栈、配置契约、排列规则、文件操作和中英文资源；未新增依赖或更改版本号。

## 验证

- `node scripts/test-visibility-lifecycle.mjs --baseline=c5c6beb250d857c991c971ba072c9d547e879bcd`：基线缓存丢失及在途结果丢弃复现成功。只从 Git 读取原定义，适配字段名称后在独立 fixture 运行。
- `node scripts/test-visibility-lifecycle.mjs`：7 项通过。编译当前生产 `fetch_missing_icons`、`accept_icon`、`trim_raw` 的完整定义；窗口、提取器与计时器使用替身，不操作真实桌面。覆盖 50 轮 raw/GPU 缓存与身份保留、隐藏在途结果、旧版本拒收、隐藏完成结果保持 32 MiB 预算，以及自动/手动、双击/托盘混合、400 次并发请求、关闭/未就绪状态。
- `cargo test --offline --lib`：301 项通过，0 失败，6 项既有测试忽略。
- `cargo test --offline --test embedded_pages`：1 项通过，验证实际 Tauri 页面及引用资源已内嵌。
- `pnpm build`：类型检查和前端生产构建通过。
- `cargo build --release --offline`：Release 构建通过。独立交付 EXE 为 6,350,848 字节，SHA256：`5AB0886B965EC18CF3D78182077AA192E366AC2B8D69E91CA36BAE17995B0BE1`。
- 使用独立交付 EXE 运行 `test-display-identity.mjs`：本机 2 块活动显示器只读检查通过。
- 使用独立交付 EXE 运行 `test-shell-image-isolation.mjs`：图标提取协议、超时、异常退出、输出限制、恢复和子进程清理检查通过。诊断模式在应用启动前返回，不运行托盘或接管桌面。
- `git diff --check`：通过。

完整 `cargo test --offline` 未能通过：既有 `tests/launcher_runtime.rs` 通过路径引入更新后的模块，却缺少 `image_proxy` 和 `topology`，导致 `E0433` 等编译错误。基线测试目标已缺失这些引用；本次保持改动范围，未修改启动器测试。

## 交付与复验边界

独立修复目录：`dist-portable/icon-visibility-fix-20261223/`，附可执行文件、README、SHA256 和本说明。Release 构建与只读诊断结果以该目录回执为准。

当前运行位置为 `dist-portable/s-Aura/s-Aura.exe`；本次未替换该运行版本、未改其配置或重启用户应用。因此，自动验证确认的是修复代码及隔离生命周期；真实桌面的视觉恢复还需更新当前应用后复验。

现场复验步骤：保留当前手动排列和布局，记录未归栏及归栏图标；连续双击隐藏/显示至少 10 轮，再交替使用托盘和双击；检查图标、归属和位置均恢复，隐藏期间桌面保持纯净。另检查自动排列下的双击与托盘恢复行为。
