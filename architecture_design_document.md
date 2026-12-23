# 架构设计文档（architecture_design_document.md）

- **产品**：s-Aura
- **文档版本**：v1.0（2026-08-09）
- **上游文档**：requirement.md v1.1、ui_ux_specifications.md v1.0

---

## 1. 技术栈选型（已确认）

| 层 | 选型 | 说明 |
| -- | ---- | ---- |
| 桌面框架 | Tauri 2.x | 便携版单 exe + resources，依赖系统 WebView2 |
| 后端 | Rust（stable，2021 edition） | 全部 Win32 集成、文件监听、配置持久化 |
| Win32 绑定 | `windows` crate（windows-rs） | 官方绑定，覆盖 Shell/GDI/DWM 全部所需 API |
| 前端 | React 18 + TypeScript 5 + Vite 5 | pnpm 包管理 |
| 前端状态 | Zustand | 轻量，无样板代码 |
| UI 组件 | 栅栏层全自绘（原生 CSS）；设置中心用 Ant Design 5 | 栅栏层不引入组件库，保体积与帧率 |
| 国际化 | i18next + react-i18next | zh-CN / en-US |
| 文件监听 | `notify` crate（底层 ReadDirectoryChangesW） | 事件驱动，零轮询 |
| 配置存储 | JSON 文件 + 原子写入 + .bak 备份 | 便携化，存 `./config/` |
| 日志 | `tracing` + 滚动文件（`./logs/`，上限 5MB） | 公开发布产品必需 |

---

## 2. 系统分层与进程模型

```
┌─────────────────────────────────────────────────────┐
│  前端（WebView2, React）— 一个 Vite 多页应用          │
│  ├─ fence 页    每显示器 1 个实例（栅栏层大窗口）      │
│  ├─ settings 页 设置中心（按需创建）                  │
│  └─ onboarding 页 首次运行引导（按需创建）             │
├──────────────── Tauri IPC（commands/events）─────────┤
│  Rust 核心（单进程）                                  │
│  ├─ desktop  桌面接管：图标层隐藏/恢复、窗口层级驻留、  │
│  │           点击穿透调度、原生右键菜单、OLE 拖拽       │
│  ├─ icons    图标服务：桌面项枚举、图标位图提取与缓存   │
│  ├─ watcher  桌面目录监听（用户桌面 + 公共桌面）        │
│  ├─ layout   布局/规则/设置的加载、原子保存、快照       │
│  ├─ monitors 显示器拓扑与 DPI 感知、变化事件           │
│  ├─ tray     托盘图标与菜单                           │
│  └─ startup  开机自启（注册表 Run 键）、单实例守护      │
└─────────────────────────────────────────────────────┘
```

**窗口架构（已确认：每屏单透明大窗口）**：每个显示器创建一个覆盖全工作区的无边框透明窗口，窗口内由 React 渲染该屏全部栅栏。N 屏 = N 个 WebView2 实例，5 栅栏单屏场景仅 1 个 WebView2，内存可控在 150MB 目标内。

---

## 3. 关键技术方案（Win32 侧）

### 3.1 系统桌面图标隐藏与恢复（P0-1 / 规则 R2）

- **隐藏**：定位 `Progman`/`WorkerW` → `SHELLDLL_DefView`，对其 `ShowWindow(SW_HIDE)`。
- **恢复**：退出钩子（含 Ctrl+C/panic handler）中 `SW_SHOW`；启动时无条件先执行一次恢复再接管（自愈上次异常退出）。
- **兜底（R2）**：即使进程被强杀，用户重启 Explorer 或桌面右键"查看→显示桌面图标"即可恢复；下次启动 s-Aura 也会自动纠正。该恢复路径写入 FAQ 文档。
- **Explorer 重启检测**：监听 `TaskbarCreated` 广播消息，自动重新执行接管流程。

### 3.2 栅栏窗口桌面层驻留（兼容 Wallpaper Engine，硬性要求）

- **首选方案 A（钉底窗口）**：窗口不设父窗口，拦截 `WM_WINDOWPOSCHANGING` 强制 `HWND_BOTTOM`，使其永远位于所有应用窗口之下；动态壁纸（WE 注入到 WorkerW，位于桌面层）仍在其下方，透明区域可透出壁纸。Fences 同类做法，与 WE 共存性最好。
- **备选方案 B（挂靠 WorkerW）**：`SetParent` 到桌面 WorkerW。仅当方案 A 在 Win+D/任务视图下表现不达标时局部启用，且需处理 WE 自建 WorkerW 的枚举兼容。
- **Win+D/Win+M**：监听并忽略最小化（`WM_SYSCOMMAND SC_MINIMIZE` 拦截 + 显示状态自恢复），保证栅栏不被"显示桌面"收走。
- 开发期设立专门验证项：WE 运行/退出/切换壁纸、Win+D、任务视图、锁屏恢复五个场景的层级正确性。

### 3.3 点击穿透（每屏大窗口的代价）

- Rust 侧维护本屏所有栅栏矩形（前端布局变化时经 IPC 同步 `set_interactive_regions`）。
- 安装低频 `WH_MOUSE_LL` 钩子（仅位置比较，无重逻辑）：光标进入任一栅栏矩形 → 清除 `WS_EX_TRANSPARENT`（窗口可交互）；离开全部矩形 → 置位 `WS_EX_TRANSPARENT`（点击穿透到桌面）。
- 右键拖拽画框场景：穿透态下由钩子识别"桌面空白处右键按下+拖动"，临时切换为交互态并转发给前端绘制预览框。

### 3.4 桌面项枚举与图标提取

- 文件项：`SHGetKnownFolderPath(Desktop + PublicDesktop)` 合并枚举。
- 系统项（此电脑/回收站等）：桌面命名空间 `IShellFolder` 枚举虚拟项（默认纳管，可设置排除）。
- 图标位图：`IShellItemImageFactory::GetImage` 按当前 DPI 取 32/48/64px，转 PNG base64 缓存（内存 LRU + 磁盘 `./cache/icons/`），前端按 path+mtime 作缓存键。

### 3.5 原生右键菜单与文件操作

- 右键菜单：Rust 侧 `IContextMenu`（含 `QueryContextMenu`/`InvokeCommand`），在窗口 UI 线程弹出于光标处，支持多选。
- 删除：`IFileOperation`（进回收站、可撤销）；重命名：`IFileOperation::RenameItem`；启动：`ShellExecuteEx`。
- 拖出到资源管理器：OLE `DoDragDrop`（前端 mousedown 判定拖出窗口边界后移交 Rust）；拖入：Tauri fileDrop 事件。

### 3.6 显示器与 DPI

- 应用声明 Per-Monitor V2 DPI 感知；`EnumDisplayMonitors` 建立拓扑，监听 `WM_DISPLAYCHANGE`/`WM_DPICHANGED`。
- 布局按"显示器指纹（设备名+分辨率）+ 相对锚点百分比"存储，实现断开迁移/接回归位（UI 规范 3.5）。

---

## 4. 前端模块划分

```
src/
├─ windows/
│  ├─ fence/          # 栅栏层页面（每屏一实例，URL 带 monitorId 参数）
│  │  ├─ FenceCanvas.tsx      # 本屏栅栏画布，右键画框、空白交互
│  │  ├─ Fence.tsx            # 单个栅栏：标题栏/折叠/缩放手柄
│  │  ├─ IconGrid.tsx / IconItem.tsx
│  │  └─ dnd/                 # 栅栏内/跨栅栏拖拽、多选框选
│  ├─ settings/       # 设置中心（AntD）：General/Rules/Appearance/About
│  └─ onboarding/     # 首次运行三步引导
├─ stores/            # Zustand：layoutStore、iconStore、settingsStore
├─ ipc/               # 全部 Tauri command/event 的类型化封装（唯一出入口）
├─ i18n/              # zh-CN.json / en-US.json
└─ theme/             # 毛玻璃/纯色、深浅色 CSS 变量
```

---

## 5. IPC API 契约（Tauri commands / events）

### 5.1 Commands（前端 → Rust）

| 命令 | 入参 → 出参 | 说明 |
| ---- | ----------- | ---- |
| `desktop_take_over` / `desktop_restore` | `()` → `Result<()>` | 接管/恢复系统图标 |
| `list_desktop_items` | `()` → `DesktopItem[]` | 枚举全部桌面项（含虚拟项） |
| `get_icon` | `{id, size}` → `{pngBase64}` | 取图标位图（带缓存） |
| `launch_item` | `{id}` → `Result<()>` | 双击启动 |
| `show_context_menu` | `{ids[], x, y}` → `Result<()>` | 原生右键菜单 |
| `rename_item` / `delete_items` | — | IFileOperation 实现 |
| `begin_drag_out` | `{ids[]}` → `Result<()>` | OLE 拖出 |
| `set_interactive_regions` | `{monitorId, rects[]}` → `()` | 点击穿透区域同步 |
| `load_state` / `save_layout` / `save_settings` / `save_rules` | — | 配置读写（保存防抖 500ms，原子写） |
| `list_monitors` | `()` → `MonitorInfo[]` | 拓扑+DPI |
| `set_autostart` | `{enable}` → `Result<()>` | 注册表 Run 键（便携版唯一注册表写入） |
| `open_settings` / `open_onboarding` | — | 打开辅助窗口 |

`DesktopItem = { id, kind: "file"|"folder"|"lnk"|"virtual", path, displayName, ext, isBroken }`

### 5.2 Events（Rust → 前端）

| 事件 | 载荷 | 触发 |
| ---- | ---- | ---- |
| `desktop-items-changed` | `{added[], removed[], renamed[]}` | 目录监听（防抖 500ms 合并） |
| `monitors-changed` | `MonitorInfo[]` | 拔插屏/改分辨率/DPI |
| `system-theme-changed` | `{dark}` | 深浅色跟随 |
| `takeover-recovered` | `{}` | Explorer 重启后重新接管完成 |
| `tray-command` | `{action}` | 托盘菜单：显隐全部/一键整理/设置/退出 |

---

## 6. 数据与目录结构

### 6.1 便携版运行目录

```
s-Aura/
├─ s-aura.exe
├─ config/
│  ├─ settings.json      # 语言、自启、外观、纳管开关
│  ├─ rules.json         # 分类规则（有序数组，首条命中生效）
│  └─ layout.json        # 栅栏布局（按显示器指纹分组）+ 图标归属
├─ cache/icons/          # 图标 PNG 缓存（可安全删除）
└─ logs/
```

- 写入策略：临时文件写入 → `rename` 原子替换，替换前滚动 `.bak`；启动时校验 JSON，损坏则回退 `.bak` 再回退默认值。
- `config/` 不可写（如放在 Program Files）时整体回退 `%APPDATA%\s-Aura\`。

### 6.2 layout.json 核心结构（示意）

```json
{
  "version": 1,
  "monitors": {
    "\\\\.\\DISPLAY1|2560x1440": {
      "fences": [{
        "id": "uuid", "title": "程序", "anchor": {"xPct": 0.02, "yPct": 0.03},
        "size": {"w": 320, "h": 260}, "collapsed": false,
        "items": ["itemId1", "itemId2"]
      }]
    }
  },
  "unassignedFenceId": "uuid"
}
```

---

## 7. 关键流程时序

**启动**：单实例检查 → 加载配置 → 恢复性自愈（3.1）→ 枚举显示器建栅栏窗口 → 枚举桌面项+应用规则（新项入未分组）→ 接管桌面 → 启动 watcher/托盘/消息监听。首次运行（无 config）则先弹 onboarding，完成后才接管。

**新图标出现**：watcher 事件 → 防抖合并 → 规则引擎定目标栅栏 → 更新 layout → 推送 `desktop-items-changed` → 前端飞入动画。

**退出**：保存布局 → 恢复系统图标 → 卸载钩子 → 退出。

---

## 8. 性能与轻量策略

- 每屏仅 1 个 WebView2；settings/onboarding 窗口关闭即销毁释放。
- 图标位图双层缓存；`desktop-items-changed` 增量更新，不全量刷新。
- 无任何轮询：文件监听、显示器变化、主题变化全部事件驱动；鼠标钩子仅做矩形比较。
- Rust release：`opt-level="z"` + LTO + strip；前端产物 gzip 后 < 500KB（栅栏页不含 AntD）。
- 动画全部使用 transform/opacity（GPU 合成层），避免 layout 抖动。

---

## 9. 风险清单（开发期优先验证）

| # | 风险 | 应对 |
| - | ---- | ---- |
| 1 | 与 Wallpaper Engine 层级冲突 | M1 前两周内完成方案 A/B 实测（最高优先级 spike） |
| 2 | Win+D 收走栅栏窗口 | SC_MINIMIZE 拦截 + 状态自恢复，纳入 spike |
| 3 | 点击穿透边界抖动 | 矩形外扩 4px 滞回；钩子内零分配 |
| 4 | WebView2 缺失（Win10） | 启动检测 → 引导页一键调用官方 Bootstrapper |
| 5 | IContextMenu 在 Tauri 窗口线程的消息泵兼容 | 独立隐藏 message-only 窗口承载菜单 |
| 6 | 被杀进程后图标不可见 | 3.1 自愈 + FAQ；不可完全消除，已在需求 R2 明确用户可手动恢复 |

---

## 10. 开发里程碑映射

| 里程碑 | 内容 |
| ------ | ---- |
| M1-Spike | 风险 1/2/3 的最小验证 demo（纯 Rust 窗口 + 空 WebView） |
| M1-Alpha | P0-1/2/5：接管、栅栏 CRUD、图标操作（单屏） |
| M1-Beta | P0-3/4/6/7：规则、折叠、持久化、多屏 |
| M1-RC | P0-8/9：托盘、设置中心、i18n、引导页、打包便携版 |

---

## 11. M2：栅栏层原生渲染引擎（2026-08-10 用户决策）

**动因**：M1 WebView 版稳态内存约 200MB（WebView2 多进程固有开销），无法满足轻量定位。用户选择"终极方案"：栅栏层弃 WebView 改原生渲染，目标稳态 ≤60MB。

### 8.1 混合形态

| 部分 | 技术 | 稳态成本 |
| ---- | ---- | -------- |
| 栅栏层（常驻） | **纯 Rust 原生渲染**：Direct2D + DirectWrite + DIB 分层窗口 | 单进程，≈50-60MB |
| 设置中心 / 首次引导（临时） | 保留 Tauri WebView（AntD 页面复用），打开才创建、关闭即销毁 | 稳态 0 |
| 托盘 / Shell 服务 / 监听 / 配置 | 不变（已全在 Rust） | — |

### 8.2 原生渲染管线

- **窗口**：每显示器一个自建 Win32 窗口（自有 WNDCLASS + wndproc），运行在专用 `fence-ui` 线程；`WS_EX_LAYERED|TRANSPARENT|TOOLWINDOW` + 钉底逻辑并入 wndproc；点击穿透沿用现有 LL 钩子切换 `WS_EX_TRANSPARENT` 机制（FIX-004 的样式守卫思路并入自有 wndproc）。
- **渲染**：每窗口一块 32bpp 预乘 DIB 帧缓冲；`ID2D1DCRenderTarget` 绑定内存 DC 绘制（圆角矩形/边框/文字/图标位图）；`UpdateLayeredWindowIndirect` 提交（支持脏矩形局部更新，拖拽幽灵等小区域高频更新不整帧搬运）。
- **文字**：DirectWrite（标题 12px 半粗、标签 11px 双行省略）；**坐标系**：D2D `SetDpi(96×scale)`，绘制逻辑像素与 M1 布局数据（锚点百分比 + 逻辑 px 尺寸）完全兼容，layout.json 无需迁移。
- **图标**：Shell 提取管线改产 raw 预乘 BGRA → `ID2D1Bitmap`（不再 PNG/base64 往返）。
- **动画**：仅动画期间 16ms SetTimer（飞入/折叠/高亮），空闲零定时器。
- **文本编辑**：重命名用子 EDIT 控件覆盖标签位置（原生插入符/IME 支持）。
- **菜单**：栅栏管理菜单改 `TrackPopupMenu` 原生菜单；图标右键沿用 IContextMenu。
- **拖入**：wry 落靶不复存在，栅栏窗口自行 `RegisterDragDrop`（IDropTarget 实现）。

### 8.3 模型层移植

前端 layoutStore/规则引擎/对账逻辑整体移植为 Rust `FenceModel`（同一份 layout.json/rules.json 契约不变）；watcher/设置/规则变更事件经通道进入 fence-ui 线程。栅栏层文案（约 15 条）用 Rust 侧 zh/en 字符串表。

### 8.4 迁移策略

原生引擎在 `src-tauri/src/native/` 并行开发，环境变量 `SAURA_NATIVE=1` 启用；WebView 栅栏层保持默认直至功能对齐（T7-9 切换默认并下线），全程产品可用。

## 12. v1.1 二期设计（2026-08-11：检查更新 + 栅栏贴边收纳）

### 12.1 检查更新（P1-4）

- **模块**：`src-tauri/src/update.rs`。HTTP 采用 **WinHTTP**（`windows` crate 仅新增 `Win32_Networking_WinHttp` feature，零新增第三方依赖；TLS/系统代理由 OS 承担）。响应体上限 64KB，超时 8s/15s，仅允许 http(s)。
- **数据源**：静态 `version.json`（契约见 deployment.md §7），地址存于 `settings.updateUrl`（空 = 不联网，满足 R5）。
- **触发**：① 启动后 8s 静默检查（独立 `saura-update` 线程，24h 节流 `lastUpdateCheck`，开关 `autoCheckUpdate`）；② 设置页手动（`check_update` 命令，`spawn_blocking` 避免阻塞异步运行时；手动检查无视"忽略此版本"）。
- **提醒分发**（`announce`）：静态 `LATEST` → `tray::refresh_labels` 重建菜单注入"发现新版本 vX.Y.Z"项（点击 `ShellExecuteW` 开下载页）；`update-available` 事件 → 设置页红点；静默检查额外发 `NativeEvent::UpdateToast` → 原生栅栏层 Toast（8s，"查看"按钮，复用删除撤销 Toast 管线，`ToastAction::OpenUrl`）。
- **版本单一来源**：`env!("CARGO_PKG_VERSION")` 经 `get_app_version` 命令供前端显示；打包脚本读 package.json。三处版本号（Cargo.toml/tauri.conf.json/package.json）同步维护。
- **新增命令**：`get_app_version` / `check_update` / `open_url`（仅 http/https 白名单）。

### 12.2 栅栏贴边收纳（P1-6）

- **模型**：`FenceConfig.dock: Option<"left"|"right"|"top">`（serde default，旧 layout.json 兼容）；`fence_rect` 对贴边栏强制吸附所在边（锚点即贴边位）。运行态：`Ui.dock_peek`（滑出集合）+ `Ui.dock_anim`（160ms ease-out 进度动画，复用 TIMER_ANIM 16ms 管线）；progress 1=收起只露 `DOCK_STRIP=8px` 细条，0=完全滑出。
- **收纳触发**：拖动松手时光标距屏幕左/右/上边缘 ≤2px（区别于既有 12px 矩形贴边吸附，避免误触）；或右键菜单"贴边收纳→左/右/上"。拖动开始即解除贴边，松手重新判定 → 同一手势天然完成收纳/取消。
- **滑出/收回**：细条矩形注册进 LL 钩子穿透区域（`update_regions` 按静止态进度计算）→ 悬停/点击细条滑出；收回由 `TIMER_DOCK` 150ms 轮询 `GetCursorPos`（含 24px 迟滞带；**仅存在滑出栏时运行**，空闲零定时器原则不破坏；交互/重命名/菜单模态期间暂停判定）。
- **全链路适配**：redraw/sync_blurs（亚克力背板随滑动）/hit_test（贴边栏置顶绘制与命中同序；未滑出时禁用缩放手柄）/drop_info（收起栏不作拖拽落靶）/dock_poll 孤儿清理（防定时器空转）。收起态细条绘制强调色抓手指示条。
- **开关**：`settings.edgeDock`（默认开）；关闭时 `undock_all` 全部还原。**仅原生引擎实现**；WebView 回退层（SAURA_WEBVIEW=1）不含此功能。

### 12.3 v1.1.1 迭代（触边反馈 + 抽屉式收纳）

- **触边预反馈**：`Ui.dock_hint: Option<(hwnd, edge)>` 在 FencePress 拖动中按与松手判定完全相同的条件（`primary_logical` 空间、`DOCK_TRIGGER=2px`）实时置位；`DrawView.edge_hint` 仅在拖动所在窗口绘制（render.rs 覆盖层，强调色 40% 填充+描边）；on_lbutton_up/Escape/rebuild 清除。
- **收纳方式**：全局默认 `Settings.dock_style`（"slide"|"drawer"，serde default "slide"）+ 单栏覆盖 `FenceConfig.dock_style: Option<String>`（菜单 id 23/24 设置，勾选显示生效值）。几何统一入口 `Ui::dock_adjust(f, rect, progress)`：slide 沿边平移留 `DOCK_STRIP`；drawer 位置贴边不动、高度向 `TITLEBAR_H` 收缩（复用 dock_peek/dock_anim 状态机与 160ms 动画）。redraw 中 drawer 收起态（p≥0.999）强制按折叠样式绘制（仅标题条）；抓手指示条仅 slide 样式。四个几何消费点（redraw/sync_blurs/update_regions/hit_test）全部经 dock_adjust，无分叉。

## 13. v1.2 三期设计（2026-08-14：文件夹传送门 P2-1，需求见 requirement.md §3.4）

**仅原生引擎实现**（WebView 回退层不含，与贴边收纳同策略）。传送门 = 一种内容源不同的栅栏：普通栏内容 = 桌面快照按归属过滤；传送门内容 = 目标文件夹顶层实时枚举。渲染/命中/滚动/折叠/贴边/多屏管线全部复用，仅在**数据源、模型隔离、拖拽语义、监听**四处分叉。

### 13.1 数据模型与持久化

- `FenceConfig` 新增（均 serde default，旧 layout.json 无损兼容；4 处构造字面量同步补默认；`src/ipc/types.ts` 同步）：
  - `portal_path: Option<String>`（camelCase `portalPath`；`Some` 即传送门栏）；
  - `portal_sort: Option<String>`（"name"|"mtime"|"type"|"size"，默认 None=name）。
- 传送门栏 `items` **恒为空且不持久化**（内容派生自文件夹，重启后重新枚举）；标题独立可改，默认=文件夹名。
- 常量：`PORTAL_MAX_ITEMS = 500`（固定，不设配置项）。

### 13.2 枚举与模型隔离

- **枚举**（shell STA 线程，复用 enumerate.rs 管线）：新增 `portal_items(path, sort) -> (Vec<DesktopItem>, total)`：`read_dir` 顶层 → 跳过 HIDDEN|SYSTEM（与桌面枚举同判据）→ 取 `fs::metadata`（mtime/size）→ 文件夹恒前 + 按 sort 排序 → 截前 500，`total` 为截断前总数。`DesktopItem` 复用（id=绝对路径；`SHGFI_DISPLAYNAME` 取名、`IShellItemImageFactory` 取图标均路径通用）。
- **模型隔离**（model.rs，防规则引擎争抢）：`Model::reconcile` / `arrange_all` / `apply_items_changed` / `init` 去重与孤儿收养 **全部跳过传送门栏**（其 items 恒空，桌面快照不含其内容，天然不相交；跳过是防御性双保险）；删除传送门栏不产生"图标回未分组"迁移；`match_rule` 不参与。
- **运行态**（native/mod.rs）：`Ui.portal: HashMap<String /*fence_id*/, PortalState { items: Vec<Item>, total: usize, status: Loading|Ready|Unavailable, epoch: u64 }>`，与桌面 `Ui.items` 分离（避免桌面 refresh_items diff 把传送门条目当"已移除"）。绘制/命中按 `portal_path.is_some()` 分派数据源；图标 D2D 缓存按 id 键控已通用。**图标懒取**：仅对可视行（滚动裁剪范围 + 一屏预取）发起 shell 图标请求，避免 500 项启动期同步取图；`epoch` 防过期刷新回写。

### 13.3 监听与失效恢复

- **watcher.rs 改造**：由"启动时固定监听 2 个桌面目录"升级为**动态注册表**——监听线程持有 `notify::RecommendedWatcher`，新增控制通道 `WatchCmd::{Add(path, fence_id), Remove(fence_id)}`（创建/删除/更换文件夹/启动加载时调用）；桌面 2 目录仍为常驻项。500ms debounce 复用，事件按路径前缀路由：桌面目录 → 既有 `refresh_snapshot` 流程；传送门目录 → `NativeEvent::PortalChanged { fence_id }` → shell 线程重枚举 → UI diff（新增项飞入动画，复用 refresh_items 手法）。
- **失效**：枚举 `read_dir` 失败 / notify watch 报错 / 路径不存在 → `status=Unavailable`，栏保留并绘制"文件夹不可用"占位（自绘,ULW 无子窗口约束）。**恢复**：仅当存在 ≥1 个 Unavailable 传送门时启动 `TIMER_PORTAL`（5s 轮询 `Path::exists`，恢复后重新 watch+枚举并停表）——沿用 TIMER_DOCK"仅异常期运行"先例，不破坏空闲零轮询原则。

### 13.4 拖拽语义（最高风险区）

- **拖出**（传送门 → 资源管理器/微信/钉钉）：完全复用 `dragout::drag_out_inline`（FIX-022 UI 线程内联）与父文件夹 `GetUIObjectOf(IDataObject)`（FIX-023；menu.rs 的"同父目录"简化对单文件夹传送门天然成立）。Ctrl+C 同理复用。
- **语义隔离**（内部拖拽）：`Interaction::IconDrag` 源为传送门条目时——普通栏/桌面空白/其它传送门均非法落点（禁止光标，松手无操作），仅外部窗口触发 drag_out；普通栏图标拖向传送门栏同样非法（`drop_info` 将传送门栏从内部拖拽落靶中剔除）。
- **外部拖入传送门**：`FenceDropTarget::Drop` 按落点栏分派——传送门栏 → 新增 `ops::import_to_folder(paths, dest)`：同卷 `IFileOperation::MoveItems`、跨卷 `CopyItems`（`GetVolumePathNameW` 判卷，对齐资源管理器默认语义）；普通栏 → 既有 `import_to_desktop`。
- **拖文件夹到桌面空白 → 二选一菜单**（FP-1 入口②）：现状桌面图标层隐藏后，空白处外部拖放大概率无接收者（栏窗口 OLE 命中仅限栏矩形互动区）。方案：LL 钩子检测"左键在外部窗口按下后持键进入桌面裸露区"时，临时将该屏层窗口全域设为 OLE 可命中（左键抬起即还原；窗口位于所有应用窗口之下，仅桌面裸露区会命中，不影响其它应用拖放）；`DragOver` 空白区对含条目 payload 给 MOVE；`Drop` 空白区：单文件夹 payload → 记录路径+落点、PostMessage 出弹式菜单（不可在 Drop 内 TrackPopupMenu 阻塞拖拽源）→「创建文件夹传送门」原位建栏（文件不动）/「移动到桌面」走 `import_to_desktop`；多项或非文件夹 payload → 直接 `import_to_desktop`（对齐拖入栏语义）。**降级预案**：若全域 OLE 命中与 LL 钩子/EXSTYLE 守卫冲突不可靠，入口②降级为"仅提示走栏菜单创建"，不阻塞发版（需求已标注该风险）。

### 13.5 入口、菜单与命令

- **栅栏菜单**（show_fence_menu，避开已用 id 1-6/10-12/20-24）：`7` 新建文件夹传送门…；`8` 转换为文件夹传送门…/更换文件夹…（按栏类型变文案）；`9` 转换回普通栅栏（仅传送门栏）；`25/26/27/28` 排序方式 名称/修改时间/类型/大小（仅传送门栏，勾选态）。转换为传送门时原托管图标回未分组（复用 delete_fence 的迁移逻辑 + undo 快照）。
- **托盘菜单**：新增「新建文件夹传送门…」（主屏默认位建栏）。
- **文件夹选择框**：shell STA 线程 `IFileOpenDialog` + `FOS_PICKFOLDERS`（owner=隐藏 shell 窗口；有泵线程满足模态要求）。
- 文案走既有 i18n 管线（中英），无硬编码。

### 13.6 性能与风险

- 指标不回退：500 项截断 + 图标懒取保证首绘与内存（4.3 稳态 ≤100MB）；监听事件驱动，仅 Unavailable 期 5s 轮询。
- 风险清单：① 空白区 OLE 全域命中与 tao EXSTYLE 守卫/LL 钩子交互（有降级预案）；② IFileOperation 移动期间 watcher 风暴（debounce 500ms 已覆盖，必要时操作期抑制自家 fence_id 刷新）；③ 大文件夹（万级）read_dir+metadata 耗时 → shell 线程异步化 + Loading 态,不阻 UI；④ 传送门指向桌面目录本身的自指场景 → 允许但其条目仍按真实文件操作，规则引擎互不干扰（items 恒空）。
- 版本：1.2.0（Cargo.toml / tauri.conf.json / package.json 三处 + 打包脚本）。
