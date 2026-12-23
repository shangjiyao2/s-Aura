# s-Aura 1.2.1 已开发功能清单

- 首次整理：2026-09-13，依据当日源码快照及实际入口；2026-09-14 按本轮 P1 修复更新相关行为，未把旧版本功能文档直接视为已实现。
- 版本：`package.json`、`src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json` 均为 **1.2.1**。
- 原审查对象：47 个应用源文件、12,790 行，另检查运行/构建配置和当时打包脚本；当前目录不是 Git 工作树。新增补丁/测试范围见 [P1 修复记录](p1_fix_report_2026-09-14.md)。
- **“有实现”不等于“验收通过”**。当前问题、触发条件、修复建议和验证边界见 [全量代码审查记录](code_review_2026-09-13.md)。原报告记录 63 项问题：P1 14 项、P2 45 项、P3 4 项；未确认 P0。P1 当前修复及验证状态以 [本轮修复记录](p1_fix_report_2026-09-14.md) 为准，独立 P2/P3 未扩修。

> 源码引用约定：未带 src/ 或 src-tauri/ 前缀的 Rust 路径（native/、desktop/、shell/、config/、tray.rs）均相对 src-tauri/src/。有实现表示存在代码路径，不表示对应功能已通过验收。保留的源码行号对应 09-13 快照；修复后的当前文件/测试入口见 P1 修复记录，不用旧行号反推当前实现。

## 1. 产品与运行结构

| 项目 | 当前实现 |
| --- | --- |
| 产品 | Windows 桌面图标栅栏管理工具；普通栏进行逻辑归组，文件操作由用户主动触发 |
| 目标系统 | Windows 10 1809+ / Windows 11 x64；这是需求支持范围，本轮未完成不同系统真机验收 |
| 框架 | Tauri 2、Rust/Win32；React 18 + TypeScript 5 + Vite；Ant Design、Zustand、i18next |
| 默认栅栏引擎 | 独立 Rust UI 线程，Direct2D/DirectWrite、分层窗口；不是常驻 WebView 画布 |
| 回退引擎 | 设置 `SAURA_WEBVIEW=1` 时使用每屏 React/WebView 栅栏；能力与 native **不完全相同** |
| 辅助界面 | 设置与首次引导是按需创建的独立 WebView 窗口，关闭不退出托盘进程 |
| 后台模块 | Shell STA 工作线程、桌面/传送门 watcher、全局鼠标钩子、托盘、更新检查 |
| 数据 | settings/rules/layout 三份 JSON；普通栏记录条目 ID，传送门记录目录路径/排序、内容运行时枚举 |

入口证据：`src-tauri/src/lib.rs:15-144`、`src-tauri/src/native/mod.rs:170-181,388-596`、`src-tauri/src/desktop/fences.rs:15-82`、`vite.config.ts:20-25`。

### 1.1 主要用户流程

1. 启动：解析便携目录 → 检测 WebView2 → 加载配置 → 单实例/引擎/托盘/监听器初始化。
2. 首次使用：语言 → 分类预览及勾选 → 自启/使用提示 → 完成并可选整理；跳过也会完成接管，但不提交新规则/不触发整理。
3. 日常使用：桌面文件枚举 → 普通栏映射/规则归位 → 栅栏、图标、菜单及拖拽操作 → 防抖保存。
4. 传送门：选择本地目录 → 加载顶层条目 → 监听变化、排序、文件操作 → 失效提示/探活恢复。
5. 辅助管理：托盘打开设置、整理、显隐；可选配置更新源；退出恢复系统桌面图标。

## 2. 两种引擎的实际能力边界

| 能力 | 默认 native | WebView 回退 |
| --- | --- | --- |
| 普通栅栏、图标网格、基础分组/规则 | 有实现 | 有实现 |
| 多显示器窗口及布局分区 | 有实现，独立主屏几何耦合等 P2 仍在 | 有实现；本轮增加全局归属校验、generation 就绪屏障和失败安全恢复，真机多屏待验 |
| 平铺列表视图、三档预设栏尺寸 | 有菜单及渲染实现 | 不应计为已实现；仅保留部分配置字段 |
| 折叠、标题改名、删除及 Toast 撤销 | 有实现 | 有实现 |
| 折叠后悬停 400ms 预览 | 未见对应普通折叠预览实现；贴边滑出是另一功能 | 有预览 UI，但交互区有缺陷（FB-09） |
| 边角缩放 | 有实现；单独顶边被让给标题拖动，并非完整八向 | 八方向处理分支 |
| Ctrl 多选、框选 | 有实现 | 有实现 |
| Shift 范围选择 | 未见实现 | 有实现 |
| Ctrl+C 系统剪贴板 | 有原生快捷键及 Shell 接入 | 未见对应快捷键接入 |
| F2、Enter、Delete、Escape | 有实现；本轮修复 P1 状态/选择边界，NC-10 等 P2 仍在 | 有实现；本轮修复重命名回滚，独立手势取消问题仍在 |
| 文件夹传送门 | 有实现 | **未实现**；保留 portal 配置不等于映射内容可用 |
| 贴边细条/抽屉、原生 Toast | 有实现 | **未实现** |
| Acrylic 独立背板 | 有 Win32/DWM 相关实现，跨屏清理有缺陷 | CSS 风格，不等价于原生独立背板 |
| 系统主题 | system 选项存在，但 native 当前错误地固定为深色 | 初始化根据 prefers-color-scheme 取样；运行期系统变化仍需验证 |
| 外部 OLE 拖出 | 在原生输入 UI 线程执行 | 仍转交 Shell 工作线程；第三方应用兼容性未实测 |

依据：原生 `native/mod.rs`、`native/model.rs`；回退 `src/windows/fence/**`、`src/stores/layoutStore.ts`。回退层仍共享设置、布局及 Shell/桌面模块，不是独立产品。

## 3. 启动、托盘与桌面接管

| 已开发功能 | 实际行为/边界 | 主要源码 |
| --- | --- | --- |
| 单实例 | 拦截第二实例，已有 WebView 时尝试聚焦；不会主动结束现有实例 | `src-tauri/src/lib.rs:37-44` |
| WebView2 检测 | 读取运行时注册表版本项；缺失时中英提示并可打开官方下载页 | `src-tauri/src/webview2.rs:14-57` |
| 首次引导/已引导启动 | onboarded 决定弹引导或启动接管 | `src-tauri/src/lib.rs:111-121` |
| 接管桌面图标层 | 查找 DefView，以 Shell“显示桌面图标”命令隐藏系统图标，自己展示托管项 | `src-tauri/src/desktop/icons_layer.rs:31-83` |
| 恢复与自愈 | 正常退出、panic hook、再次启动有恢复逻辑；Explorer 重启尝试重接管 | `src-tauri/src/lib.rs:28-34,80-81,137-139`、`desktop/icons_layer.rs:39-57` |
| 桌面宿主层级 | Z 序粘附、穿透样式、前台/桌面变化后的纠正；目标是壁纸之上、应用之下 | `desktop/window_layer.rs:29-121`、`desktop/click_through.rs` |
| 双击空白显隐 | 纯净隐藏：藏起栅栏但系统图标仍隐藏；再次双击恢复 | `desktop/click_through.rs:313-350`、`src-tauri/src/tray.rs:138-170` |
| 托盘显隐 | 隐藏栅栏时临时恢复系统图标，显示时按此前接管状态恢复 | `src-tauri/src/tray.rs:133-170` |
| 托盘操作 | 显隐、一键整理、新建传送门、设置、退出；发现新版时注入下载入口 | `src-tauri/src/tray.rs:63-119` |
| 设置窗口复用 | 已有窗口聚焦，否则按需创建；关闭设置/引导不退出应用 | `src-tauri/src/commands.rs:256-264,303-320`、`lib.rs:128-135` |
| 无控制台窗口 | exe 使用 Windows 子系统入口 | `src-tauri/src/main.rs:1-7` |

**边界**：强杀不会执行正常退出回调；可再次启动或通过系统“显示桌面图标”恢复，不能宣称强杀时即时自动恢复。动态壁纸、Win+D/Win+M、Explorer 重启和睡眠唤醒的兼容性需要真机验证。

## 4. 桌面枚举、图标与 Shell 文件操作

| 已开发功能 | 实际行为/边界 | 主要源码 |
| --- | --- | --- |
| 桌面枚举 | 用户桌面与公共桌面顶层；文件/文件夹/lnk/url；过滤 Hidden/System | `src-tauri/src/shell/enumerate.rs:25-87` |
| 虚拟系统图标 | 可纳管“此电脑”“回收站”两个虚拟项，不是全部 Shell 命名空间图标 | `shell/enumerate.rs:19-23,116-137` |
| Shell 显示名 | 使用系统显示名，包含系统隐藏扩展名相关行为 | `shell/enumerate.rs:90-113` |
| 图标提取 | IShellItemImageFactory → BGRA；提供原生 raw 和前端 PNG data URL，透明度兜底 | `src-tauri/src/shell/icon.rs` |
| 图标尺寸 | small/medium/large 对应 32/48/64 逻辑尺寸，设置可选 | `src/windows/settings/main.tsx:283-295`、`native/mod.rs` |
| 启动 | 双击/Enter 通过 Shell 默认打开动作，支持普通文件/文件夹/快捷方式/虚拟项 | `shell/ops.rs:13-25`、`native/mod.rs:1706-1709` |
| 原生上下文菜单 | IContextMenu；IContextMenu2/3 消息转发，支持第三方延迟级联菜单的接线 | `src-tauri/src/shell/menu.rs:66-227` |
| 重命名 | F2/内联编辑；隐藏扩展名时补回原扩展名；IFileOperation | `native/mod.rs:2002-2137,2215-2298`、`src/windows/fence/IconItem.tsx:49-65`、`shell/ops.rs:28-39` |
| 删除文件 | Delete 接 IFileOperation，过滤虚拟项；设置 FOF_ALLOWUNDO 等标志 | `native/mod.rs:1712-1725`、`shell/ops.rs:42-55` |
| 系统复制 | native Ctrl+C 构造 IDataObject、Preferred DropEffect、OleSetClipboard | `native/mod.rs:1728-1742`、`shell/dragout.rs:145-185` |
| 内存图标缓存 | native raw/D2D 位图、前端 ID 缓存、Shell `(id,size)` PNG 缓存 | `native/mod.rs`、`native/render.rs:480-497`、`src/stores/iconStore.ts:52-58`、`shell/mod.rs:326-334` |

**未完成或不能保证**：`is_broken` 恒为 false，失效快捷方式检测未实现；删除/取消/部分完成以及不可回收介质的真实行为本轮未验收。本轮修复跨父目录多选、图标命中/选区的 P1；独立缓存生命周期及原生失败重命名 UI 等 P2 仍见原报告，不能把“接入 Shell”写成“与 Explorer 完全一致”。

## 5. 普通栅栏与内部交互

| 已开发功能 | 实际行为/边界 | 主要源码 |
| --- | --- | --- |
| 新建普通栏 | 空白右键拖框、栏菜单新建、内部图标拖至空白建栏 | `native/mod.rs:2335-2655,3329-3388`、`src/windows/fence/FenceCanvas.tsx:167-179,272-329,525-539` |
| 标题改名 | 原生编辑框/前端内联编辑；支持中文输入流程 | `native/mod.rs:2002-2137,2237-2241`、`src/windows/fence/Fence.tsx` |
| 移动与缩放 | 标题拖动、边角缩放、最小 160×120；网格吸附和边缘约束 | `native/model.rs:402-489`、`native/mod.rs:2927-2998,3259-3327`、`src/stores/layoutStore.ts:298-348` |
| 折叠/展开 | 标题双击或菜单切换，持久化 collapsed；native 有高度动画 | `native/mod.rs:1061-1084`、`src/windows/fence/Fence.tsx` |
| 删除栏 | 普通栏意图将成员回未分组，不直接删除真实文件；Toast 5 秒撤销 | `native/model.rs:612-635`、`native/mod.rs:2510-2531`、`src/windows/fence/FenceCanvas.tsx:412-425` |
| 预设尺寸 | native 小 240×200、中 320×260、大 480×400 | `native/mod.rs:2631-2655` |
| 视图 | native 图标网格/平铺列表逐栏切换并保存；fallback 主要为网格 | `native/render.rs:58-104,313-685`、`native/mod.rs:2616-2628` |
| 选择 | 单选、Ctrl 多选、栏内框选、选中/悬停反馈；fallback 另有 Shift 范围选 | `native/mod.rs:2753-2859,3052-3094`、`src/windows/fence/FenceCanvas.tsx:57-81` |
| 内容浏览 | 超出栏高时滚轮滚动；native 两种视图各自计算内容高度 | `native/mod.rs:3392-3427`、`native/render.rs:95-104`、`src/windows/fence/fence.css` |
| 内部归组与排序 | 同一交互画布内跨栏、栏内插入排序、多选拖动、空白建栏 | `native/model.rs:709-732`、`native/mod.rs:3329-3388`、`src/stores/layoutStore.ts:350-364` |
| 拖拽反馈 | 落栏高亮、幽灵图标、数量角标；Escape 取消入口 | `native/render.rs`、`src/windows/fence/FenceCanvas.tsx:94-179,472-495` |
| 折叠悬停预览 | fallback 有 400ms 预览层；其点击穿透联动尚有缺陷 | `src/windows/fence/Fence.tsx:72-78,159-162` |

**重要边界**：多屏创建窗口不等于已支持完整整栏跨屏迁移；普通栏内部归组不移动真实文件。本轮修复默认栏有效性、跨屏认领、回退重命名回滚及可见选择范围的 P1；整组快照撤销等独立 P2 仍见审查报告。

## 6. 自动分类与规则管理

| 已开发功能 | 实际行为/边界 | 主要源码 |
| --- | --- | --- |
| 默认分类 | 程序、文档、图片、视频、压缩包、文件夹六类；未命中去未分组 | `src-tauri/src/config/models.rs:85-115` |
| 匹配规则 | 有序首条命中；扩展名/文件夹匹配；跳过 disabled；虚拟项不匹配 | `native/model.rs:113-125`、`src/rules/engine.ts:9-26` |
| 分类名称 | `@category:` 令牌解析为中英分类标题；按目标标题寻找/创建普通栏 | `native/model.rs:266-327`、`src/rules/engine.ts:23-26` |
| 新文件/漏项归位 | watcher 事件后对账；native/回退均有无归属条目恢复逻辑 | `native/model.rs:266-366`、`src/stores/layoutStore.ts:377-394` |
| 一键整理 | 托盘触发重新分配普通项，保留虚拟项既有归属；不整理传送门内容 | `src-tauri/src/tray.rs:98-100`、`native/model.rs:331-366`、`src/stores/layoutStore.ts:398-420` |
| 规则 UI | 启停、添加、删除、编辑扩展名、恢复默认；中英逗号/空白分隔、去前导点、转小写 | `src/windows/settings/main.tsx:139-240` |
| 引导预览 | 按规则统计当前桌面条目命中数，可勾选启用的规则 | `src/windows/onboarding/main.tsx:36-44,83-112` |

**部分实现说明**：新规则目标固定为当前语言的“新建栅栏”，没有目标名称编辑、规则排序或新建文件夹匹配类型的 UI。修改规则主要影响无归属/新增项，不会自动重排所有已有归组；可主动执行一键整理。持续写入、外部改名等独立问题仍在，多屏对账的 P1 修复见本轮记录；不能笼统宣称所有情况下两秒内正确分类。

## 7. 外部拖放与文件夹传送门

### 7.1 外部拖放

| 已开发功能 | 实际行为/边界 | 主要源码 |
| --- | --- | --- |
| 系统拖出 | 内部拖动命中外部窗口后移交 OLE；原生在输入线程执行；支持 Esc 取消 | `native/mod.rs:2721-2740,2987-3050`、`src-tauri/src/shell/dragout.rs:121-143` |
| 普通栏外部导入 | 按协商效果复制/移入用户桌面，依据实际成功路径归入目标屏/栏；桌面顶层路径原样保留 | `native/dragdrop.rs`、`shell/ops.rs`、`shell/transfer.rs` |
| 传送门外部导入 | 默认同卷移动、跨卷复制；Ctrl 强制复制、Shift 强制移动 | `native/dragdrop.rs:26-38,93-110,239-253`、`shell/ops.rs:145-189` |
| 文件夹拖至空白 | Drop 返回前同步选择目录引用或已协商的复制/移动；传输完成后才回执；取消/仅引用不宣称复制成功 | `native/dragdrop.rs`、`native/mod.rs`、`shell/drop_operation.rs` |
| 外部拖拽命中 | 钩子武装接收面，分层窗口空白处绘制近透明帷幕参与 OLE 命中 | `desktop/click_through.rs:491-516`、`native/mod.rs` |
| 来源隔离 | 传送门与普通栏的内部拖拽互相禁止；来源识别有 Desktop 自指例外 bug | `native/mod.rs:1293-1364,1757-1759`、`native/dragdrop.rs:45-89` |

**验收边界**：本轮针对 DND-01～03、SHL-01 修复跨卷效果、提前确认、拒收误落桌面及跨父聚合，并补回归测试；仍未完成真实 Shell/OLE 文件迁移和第三方应用验收。

### 7.2 文件夹传送门（仅 native）

| 已开发功能 | 实际行为/边界 | 主要源码 |
| --- | --- | --- |
| 创建入口 | 栏右键/托盘选择目录；外部文件夹拖至空白菜单；普通栏转换 | `native/mod.rs:1560-1613,2335-2655`、`tray.rs:102-107` |
| 目录选择 | 系统文件夹选择框，独立短命 STA，避免模态选择占用主要 Shell 队列 | `src-tauri/src/shell/mod.rs:204-206,383-408` |
| 顶层映射 | 不递归；文件夹/快捷方式/普通文件；过滤隐藏和系统项；子文件夹交给 Explorer 打开 | `shell/enumerate.rs:140-226` |
| 映射 UI | 文件夹标题/徽标；Loading/Ready/Unavailable 状态；不可用时提示路径 | `native/mod.rs:904-932,1745-1900`、`native/render.rs` |
| 四类排序 | 名称自然序、修改时间新在前、大小大在前、类型；文件夹恒前，名称作为稳定次序 | `shell/enumerate.rs:184-203`、`native/mod.rs:2566-2578` |
| 容量限制 | 单栏最多显示排序后的 500 项，保存截断前总数并显示 500+ | `config/models.rs:157-158`、`shell/enumerate.rs:184-203`、`native/mod.rs:917-919` |
| 监听刷新 | 动态目录注册、同目录引用计数、500ms 防抖；结果 epoch 过滤过期加载 | `src-tauri/src/watcher.rs`、`native/mod.rs:1845-1849` |
| 失效恢复 | Unavailable 栏保留，5 秒异步重枚举探活；成功后重挂监听，in_flight 抑制重复探活 | `native/mod.rs:1863-1967` |
| 可视图标懒取 | 根据滚动和视口范围补取图标；折叠展开/缓存回收边界尚有缺陷 | `native/mod.rs:1902-1936` |
| 文件操作 | 打开、原生菜单、Ctrl+C、F2、选择、Delete、内外交接拖出，作用于真实目录项 | `native/mod.rs:1706-1742,2215-2303,2753-2859` |
| 更换与转换 | 更换目录、转回普通栏；普通栏转传送门的原成员意图回未分组，可撤销布局转换 | `native/model.rs:490-609`、`native/mod.rs:1585-1611` |
| 通用栏能力 | 复用拖动、缩放、折叠、视图、贴边、外观、多屏和持久化 | `native/model.rs`、`native/mod.rs` |

边界：不做子目录下钻；网络路径/映射盘不在确认支持范围；500 上限固定；不支持传送门内手动排序；标题完整路径 tooltip 未完成。本轮 NC-03 修复换目录/重建时的旧内容操作及迟到请求；独立监听就绪/失效恢复问题仍见 WATCH-01/02。

## 8. 外观、动效与贴边收纳

| 已开发功能 | 实际行为/边界 | 主要源码 |
| --- | --- | --- |
| 风格 | 毛玻璃/纯色；native 每栏独立背板及降级尝试；Win11 圆角请求 | `native/blur.rs:53-168`、`src/windows/settings/main.tsx:244-257` |
| 透明度 | UI 滑块 0.20～0.80、步长 0.02，完成拖动后提交到后端 | `src/windows/settings/main.tsx:258-268` |
| 主题 | 深色/浅色/system 设置入口；native system 当前失效（NC-21） | `src/windows/settings/main.tsx:270-282`、`native/mod.rs:401-404` |
| 图标大小/网格 | 三档图标大小，网格吸附开关 | `src/windows/settings/main.tsx:283-302` |
| 动效与减弱 | 新项飞入、折叠高度、贴边滑出/收回、拖拽反馈；减少动画开关 | `native/mod.rs:639-812,1061-1084,1396-1405`、`src/theme/global.css` |
| 贴边方向 | native 左/右/上边缘收纳；拖动触边提示及菜单选择；不包含底边 | `native/model.rs:653-706`、`native/mod.rs:2433-2471,2938-2962` |
| 两种收纳方式 | 细条/抽屉标题条；全局默认及单栏覆盖，随布局保存 | `src/windows/settings/main.tsx:303-322`、`native/mod.rs:2580-2614` |
| 贴边展开/收回 | 悬停/点击展开、迟滞收回；操作期间避免收回；拖离/菜单取消 | `native/mod.rs:639-812,1975-1997` |
| 总开关 | 关闭贴边时还原已贴边栏，并禁用设置中的默认方式选择 | `native/mod.rs:1440-1445`、`src/windows/settings/main.tsx:311-321` |

性能表述以实现为限：存在事件驱动及动画/收纳/失效恢复定时器；未在本轮测量稳态内存、空闲 CPU、冷启动或动画帧率，不沿用旧文档的实测数字作为当前版本结论。

## 9. 多显示器与环境适配

| 已开发功能 | 实际行为/边界 | 主要源码 |
| --- | --- | --- |
| 每屏窗口 | 枚举设备名、坐标、尺寸、DPI，每屏创建原生或回退窗口 | `native/mod.rs:185-253,528-596`、`src-tauri/src/desktop/fences.rs:32-81` |
| 显示器指纹 | 使用“设备名\|分辨率”保存独立分区；不是 EDID 等物理唯一指纹 | `src-tauri/src/commands.rs:225-253`、`native/mod.rs:185-253` |
| 坐标与缩放 | 屏幕物理坐标和窗口内逻辑坐标换算，渲染 Surface 设置 DPI | `src-tauri/src/commands.rs:216-222`、`desktop/click_through.rs`、`native/render.rs:238-248` |
| 热插拔/分辨率变化 | 显示消息通知后重建窗口和布局绑定 | `native/mod.rs:1626-1704`、`desktop/click_through.rs:251-277` |
| 离线分区收养 | 不在线的旧指纹分区迁入主屏，保存时清退旧分区 | `native/model.rs:142-230`、`src/stores/layoutStore.ts:101-117` |
| 空白鼠标穿透 | 可交互矩形以外穿透；拖拽/菜单等临时扩大交互面，存在滞回逻辑 | `desktop/click_through.rs:491-524`、`src/windows/fence/FenceCanvas.tsx:39-54` |
| 外部窗口命中 | 按 Z 序/窗口矩形查找，排除隐藏和 cloaked 窗口，辅助 OLE 交接 | `src-tauri/src/desktop/hit_test.rs:20-81` |

未实现断开的显示器接回后自动“原位归还”。主屏尺寸/指纹耦合、多屏 Acrylic 背板等独立 P2 仍在；回退重建 WIN-01 已增加安全切换/恢复及测试，本项仍不能写“多屏真机验收通过”。

## 10. 设置、引导与本地化

| 已开发功能 | 实际行为/边界 | 主要源码 |
| --- | --- | --- |
| 四个设置页签 | 常规、规则、外观、关于；共享 Settings/Rule 类型与 command 封装 | `src/windows/settings/main.tsx:107-469`、`src/ipc/**` |
| 常规设置 | system/zh-CN/en-US、自启、是否纳管系统图标 | `src/windows/settings/main.tsx:107-135` |
| 即改即存 | 大多数控制项调用保存；透明度在完成拖动后保存、文本输入在失焦保存；广播供引擎应用 | `src/windows/settings/main.tsx:66-87,163-179,258-268,429-443`、`src-tauri/src/commands.rs:49-100` |
| 自启实现 | HKCU Run，当前 exe 绝对路径带引号；开关变化/引导完成时应用 | `src-tauri/src/autostart.rs:11-47`、`src-tauri/src/commands.rs:62-65,275-300` |
| 三步引导 | 语言、分类预览/勾选、自启/操作提示；完成时保存并接管，可触发整理 | `src/windows/onboarding/main.tsx:23-137` |
| 跳过分类 | finish(false) 不传规则且 arrange=false；并非退出应用或拒绝接管 | `src/windows/onboarding/main.tsx:51-56,111-114`、`src-tauri/src/commands.rs:275-300` |
| 中英资源 | 两套 i18next 资源；前端系统语言按 navigator.language 检测 | `src/i18n/index.ts:9-22`、`src/i18n/zh-CN.json`、`src/i18n/en-US.json` |
| 原生/托盘语言 | 使用 Windows UI 语言或设置值生成中英原生菜单与提示 | `src-tauri/src/tray.rs:22-60`、`native/model.rs` |

实现限制：没有完整加载/失败/提交中状态；多窗口设置同步和保存失败反馈存在问题。无障碍名称、HTML lang 和少量文案未完成闭环；回退从显式语言切回 system 的缺陷见 FB-11，自启迁移/失败状态见 SYS-01/02。

## 11. 更新检查

| 已开发功能 | 实际行为/边界 | 主要源码 |
| --- | --- | --- |
| 可配置源 | 设置 version.json URL；没有内置更新服务器，源留空时不发起更新请求 | `src/windows/settings/main.tsx:425-444`、`src-tauri/src/update.rs:139-147` |
| 手动检查 | 关于页按钮，显示 upToDate/updateAvailable/ignored/unconfigured/failed 等状态 | `src/windows/settings/main.tsx:333-405`、`src/ipc/types.ts:113-125` |
| 启动检查 | 延迟 8 秒，开关可关闭，成功检查时间用于 24 小时节流 | `src-tauri/src/update.rs:197-227` |
| 版本与说明 | 运行时版本来自 Cargo；读取远端 version、notes、notesEn、url；数字段比较支持 v 前缀 | `src-tauri/src/update.rs:14-38,64-103` |
| 三路提醒 | 托盘新版项、update-available 事件/设置页红点；后台检查可发 native Toast | `src-tauri/src/update.rs:169-187`、`src-tauri/src/tray.rs:71-83` |
| 忽略版本 | 保存 ignoredUpdateVersion；自动检查跳过该版，手动检查仍可查看 | `src-tauri/src/update.rs:159-166`、`src/windows/settings/main.tsx:385-397` |
| 外部打开 | 仅允许 http/https，通过系统 Shell 打开下载页；不在应用中自动安装/替换 exe | `src-tauri/src/update.rs:106-135` |
| 网络边界 | WinHTTP、系统 TLS/代理、超时、HTTP 状态检查、64KiB 响应上限、更新字段限长/控制字符过滤 | `src-tauri/src/update.rs:16-17,85-103,263-390` |

注意：版本比较是简化数字段比较，不是完整 SemVer 库。更新 URL 解析、旧提醒撤回、并发回写有缺陷（UPD-01/02、CFG-01）；未对真实更新站点做端到端验收。

## 12. 配置、日志与构建交付

| 已开发功能 | 实际行为/边界 | 主要源码 |
| --- | --- | --- |
| 便携目录 | 优先 exe 同级 config/cache/logs；根目录写探测失败后回退 APPDATA/s-Aura | `src-tauri/src/config/mod.rs:18-50` |
| 配置模型 | settings、rules、layout；camelCase 契约；新字段 serde default 兼容早期配置 | `src-tauri/src/config/models.rs`、`src/ipc/types.ts` |
| 配置回退 | 主 JSON 不能读取/解析时尝试 `.bak`，再回到默认值 | `src-tauri/src/config/store.rs:7-21` |
| 保存与备份 | `.tmp` 写入、旧主文件转 `.bak`、新文件替换；内存副本同步；存在并发/失败边界问题 | `src-tauri/src/config/store.rs:24-32`、`src-tauri/src/config/mod.rs:78-113` |
| 布局保存 | 锚点百分比、尺寸、成员顺序、折叠、视图、贴边方式、portal 路径/排序；每屏合并及 retire 分区 | `config/models.rs:131-185`、`src-tauri/src/commands.rs:109-134` |
| 防抖保存 | 普通布局修改约 500ms 后写入；初始化/重建存在即时保存路径 | `native/mod.rs:1185-1210`、`src/stores/layoutStore.ts:58-70` |
| 日志 | tracing 日滚动文件；debug 另输出控制台日志；保留日志 worker guard | `src-tauri/src/logging.rs:8-27` |
| 前端构建 | tsc 严格检查 + Vite，生成 fence/settings/onboarding 三入口 | `package.json:6-10`、`tsconfig.json`、`vite.config.ts:18-28` |
| Rust 构建 | Tauri build.rs；release 体积优化、LTO、panic=abort | `src-tauri/build.rs`、`src-tauri/Cargo.toml:61-66` |
| 便携打包 | 读取 release exe，生成 README、版本化 portable zip；不生成系统安装器 | `scripts/package-portable.mjs:7-40`、`src-tauri/tauri.conf.json:18-20` |
| 辅助脚本 | 占位图标生成；Win32 窗口诊断；历史一次性 patch 脚本 | `scripts/gen-icon.mjs`、`scripts/diag-t1.ps1`、`scripts/patch-*.py` |

**交付边界**：`cache/` 目录虽然创建，但未发现当前图标磁盘缓存读写接入；实际缓存主要在内存。PKG-01 已改为独立 staging，只发布成功 ZIP，不清空运行配置目录；本轮仅运行 mock 测试，没有实际执行打包脚本。诊断脚本包含 SetCursorPos，不是纯粹无副作用的静态检查；历史 patch 脚本不应当作可重复构建流程。

## 13. 尚未实现、部分实现与历史文档纠偏

下列不计作“已完成的完整功能”：

| 功能/承诺 | 当前状态 |
| --- | --- |
| 多套布局快照与切换 | 未见入口/实现；单次删除 Toast 快照不是多套布局产品功能 |
| 配置导入导出、云同步 | 未见入口/实现；读取本地 JSON 不等于导入导出功能 |
| Everything / 桌面快速搜索 | 未见入口/实现 |
| 桌面分页、翻页/手势页面 | 未见入口/实现；当前有内容滚动，不等于分页 |
| 断屏接回原位归还 | 未实现，现为离线分区由主屏收养 |
| 桌面系统右键注入新建项 | 未实现 Shell 扩展；现有入口为栏菜单/托盘/右键画框 |
| 完整外观深度自定义 | 已有风格/透明度/主题/图标尺寸，未见任意颜色、间距、圆角等完整编辑器 |
| 任意规则目标与优先级编辑 | 数据模型支持部分字段，但当前 UI 没有目标名/排序/匹配类型编辑 |
| 原生全套键盘桌面操作 | 未见 Ctrl+A、Ctrl+X/V/Z、方向键导航、Shift 范围选择；不能按 Explorer 全量快捷键验收 |
| 失效快捷方式检测 | is_broken 为占位 false，未实现检测 |
| 同类桌面软件冲突检测 | 需求提出，但当前未见 Fences 等检测/提示实现 |
| ARM64 | 不在当前确认交付范围 |
| 传送门完整路径 tooltip、加载旋转、排序重排动效 | 没有完整实现；500+ 标记和不可用路径提示已有 |
| 传送门网络路径/目录下钻/可调容量/手动排序 | 明确不在当前确认范围，不按已开发功能处理 |

旧 `features_v1.0.md` 中把“检查更新/传送门”列为候选，现已经开发；`deployment.md` 仍有 1.0.0 及旧“未实现”段落，不能作为 1.2.1 的单一功能依据。旧审计的“无 P0/P1”只代表其当时检查范围，不代表本轮结果。

## 14. 审查覆盖与验证边界

| 模块 | 本轮覆盖 |
| --- | --- |
| 默认原生引擎 | `native/mod.rs`、`native/model.rs` 全部；绘制、blur、dragdrop 全部 |
| 桌面集成 | `desktop/{mod,click_through,fences,hit_test,icons_layer,window_layer}.rs` 全部 |
| Shell 与监听 | `shell/{mod,enumerate,icon,menu,ops,dragout}.rs`、`watcher.rs` 全部 |
| 设置/引导 | 两窗口 TSX、Settings Store、IPC types/封装、i18n 资源/初始化、全局样式和 HTML |
| WebView 栅栏 | `src/windows/fence/**`、layout/ui/icon Stores、rules/engine 全部 |
| 启动与基础设施 | lib/main/commands、config、autostart、tray、update、logging、webview2；清单与构建/权限配置 |
| 脚本 | 当前打包/图标生成/诊断；历史 patch 仅核用途与边界，不执行/重审其被替代的旧实现 |
| 排除 | node_modules、Cargo 依赖的全面审计、dist/target 生成物、发布 exe 逆向；只为验证具体问题窄读已锁定 Tauri/notify 源码 |

### 原始审查验证（2026-09-13）

- 前端生产构建、Rust 离线 check 均通过；当日 Rust 测试命令运行 **0 项测试**。
- Clippy 有 11 条独立警告，主要为写法/类型复杂度，未把它们充当功能 bug。
- URL 当前函数独立测试：1 项通过、2 项失败；其余包含静态审查及有限内存/故障注入模型，不是全面原生端到端测试。
- 未触碰正在运行的便携实例；未做真实文件移动/删除、注册表修改、Explorer 重启、显示器切换或第三方拖拽验证。
- 09-13 交付为功能盘点和问题记录；09-14 已实施本轮 P1 补丁并新增回归测试。最终测试数量、复核结论及待执行人工矩阵见 [P1 修复记录](p1_fix_report_2026-09-14.md)。


