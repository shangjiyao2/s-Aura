# DeskBox 学习点与 s-Aura 实现可行性

- 日期：2026-12-22。
- 目标：保存两轮 DeskBox 学习分析，评估能否在 s-Aura 当前技术栈与界面语言下落地。
- 本次范围：只读源码评估与文档交付，不修改业务代码、不安装依赖、不启动或接管桌面。
- 证据边界：以下结论来自当前工作区源码和测试阅读；仓库截图仅作设计参考，不代表本次运行结果。

> 后续实施：用户已选择前两阶段，已完成的改动、验证和剩余边界见 [前两阶段实施记录](features_deskbox_stage12.md)。本文件保留原始评估，不能将其中的历史“未实现”状态当作实施后的现状。

> 2026-12-23：默认原生桌面的多屏档案与 Shell 图像进程隔离已实现，见 [第三阶段实施记录](features_deskbox_stage3.md)。物理归档仍未纳入本次范围。

> 后续物理归档首版（同卷、独立预览、身份化撤销与持久化恢复）见 [第四阶段实施记录](features_physical_archive.md)。原始评估中的待实现项应以对应实施记录为准。

## 1. 约束与当前系统

“不改变语言”同时按编程语言与界面语言处理：

1. 保留 Rust、React 18、TypeScript、CSS、Tauri 2、Ant Design 5、Zustand 和现有 Win32 集成。
2. 默认桌面保持 Rust 原生 Direct2D/DirectWrite 渲染；`SAURA_WEBVIEW=1` 才走 React/WebView 桌面回退。设置、搜索和首次引导仍是 React/TypeScript。入口见 [lib.rs](src-tauri/src/lib.rs)。
3. 保留 `zh-CN` / `en-US` / 跟随系统的选择与现有中英文资源机制。新增文案同时覆盖两种语言，不擅自切换用户设置。见 [i18n](src/i18n/index.ts) 与 [原生文案入口](src-tauri/src/native/model.rs)。
4. 普通栅栏调整图标归属，通常不搬动真实文件；文件夹传送门映射真实目录，导入才涉及物理文件操作。不能将普通自动整理悄然改成文件搬家。
5. 借鉴设计目标和边界处理，不要求逐行移植 C#/XAML，也不以切换到 WinUI 或 .NET 为实施前提。

## 2. 全部学习点记录

### L01 — 真实文件、运行时状态与呈现分离

- 文件路径与文件夹构成数据来源；图标、选中状态、加载状态是运行时表现。映射目录与移动文件是两种操作。
- 刷新尽量复用同一条目的对象，保留选中状态和有效图标；按路径与手动排序策略合并新增、删除和原有条目。
- 手动排序独立于文件枚举顺序：运行中的有效顺序优先，重启或切换目录后回退到持久化顺序。
- DeskBox 参考：[WidgetItem](DeskBox-main/src/DeskBox/Models/WidgetItem.cs)、[WidgetManualOrderPolicy](DeskBox-main/src/DeskBox/Models/WidgetManualOrderPolicy.cs)。

### L02 — 先显示文件，再异步补齐图标

- 首次枚举不等待图标、子文件夹数量、快捷方式目标等慢信息，先交付可操作列表和兜底图标。
- 图标按有界批次补齐，已完成结果立即交付，不让一个慢文件阻塞所有已完成图标。
- 用 generation、预期路径、文件版本和请求规格拒绝过期回写；取消页面等待不等于取消共享提取。
- DeskBox 参考：[ItemHydration](DeskBox-main/src/DeskBox/ViewModels/WidgetViewModel.ItemHydration.cs)、[WidgetIconDeliveryTests](DeskBox-main/tests/DeskBox.Tests/WidgetIconDeliveryTests.cs)。

### L03 — 图标缓存按身份、预算和生命周期管理

- 区分通用类型图标、快捷方式专有图标、媒体缩略图；键覆盖文件版本、尺寸与显示策略。
- 缓存同时限制数量与字节量，复用并发请求，失败冷却并允许有限重试。
- 移除缓存条目不代表释放内存：模型、渲染器和页面仍持有的位图也要按生命周期解除引用。
- Shell 图像提取通过代理进程隔离第三方扩展；批处理减少进程启动开销，超时控制卡死，崩溃不影响宿主。
- DeskBox 参考：[IconHelper](DeskBox-main/src/DeskBox/Helpers/IconHelper.cs)、[ShellThumbnailProxy](DeskBox-main/src/DeskBox/Helpers/ShellThumbnailProxy.cs)。

### L04 — 文件监控是变化信号，快照是事实来源

- 浅层文件监控与 Shell 通知配合，事件防抖、合并、按根目录和代际路由；缓冲溢出时回退到权威完整读取。
- “读取失败/部分成功”与“确实为空”必须区分。个人与公共桌面独立读取，一方失效不清空另一方及未确认丢失的内容。
- 批量导入期间延迟旧快照提交，避免异步枚举覆盖刚加入的条目；根目录改名、离线和访问拒绝有恢复路径。
- DeskBox 参考：[FolderWatcherService](DeskBox-main/src/DeskBox/Services/FolderWatcherService.cs)、[DesktopFolderSnapshot](DeskBox-main/src/DeskBox/ViewModels/DesktopFolderSnapshot.cs)。

### L05 — 拖拽决策、执行、结果与撤销分层

- 用纯函数统一判断复制、移动、快捷方式及目录/应用/回收站落点；修饰键、来源保护和允许效果共同决定结果。
- 预览计划不直接操作文件；执行依实际完成回执记账，部分成功要准确呈现。
- 文件移动、配置提交、恢复日志与撤销凭据形成明确生命周期；撤销前检查文件身份，不能只凭同名路径动文件。
- 持久化失败不能算成功，恢复/撤销需可重复执行且不伤及后续替换文件。
- DeskBox 参考：[TransferIntentEngine](DeskBox-main/src/DeskBox/Services/TransferIntentEngine.cs)、[DesktopOrganizationTransaction](DeskBox-main/src/DeskBox/Services/DesktopOrganizationTransaction.cs)、[WidgetLayoutStore](DeskBox-main/src/DeskBox/Services/WidgetLayoutStore.cs)。

### L06 — 桌面驻留、原图标位置和多屏布局分开

- 独立顶层格子通过 Explorer owner 与 Z-order 协作；设置 owner 不等于 SetParent 子窗口嵌入。
- 只使用已存在且经核验的桌面宿主，启动观察稳定状态，避免干扰 Explorer 自己恢复图标。
- 窗口操作幂等，层级正确时避免重复重排与闪烁；失效后限频恢复。
- 原桌面图标按完整解析路径/PIDL 匹配，避免同名目录、快捷方式、个人和公共桌面误配。
- 图标搬出前捕获坐标，移动成功后更新账本；手动拖回尊重用户落点，冲突改名不抢占旧位置。
- 格子布局按显示器身份/拓扑保存；拔屏、DPI、旋转、游戏分辨率与睡眠唤醒由稳定观察、代际校验和整体投影协调。
- DeskBox 参考：[WidgetLayerService](DeskBox-main/src/DeskBox/Services/WidgetLayerService.cs)、[DesktopIconPositionService](DeskBox-main/src/DeskBox/Services/DesktopOrganization/DesktopIconPositionService.cs)、[WidgetTopologyLayoutService](DeskBox-main/src/DeskBox/Services/WidgetTopologyLayoutService.cs)。

### L07 — 统一格子外壳，业务内容独立

- 标题栏、背景、边框、操作区、折叠入口采用同一组件语言；文件、天气、音乐等内容填入各自区域。
- 容器负责公共交互与布局，业务内容负责呈现，避免每种格子复制整套窗口实现。
- DeskBox 参考：[WidgetShell.xaml](DeskBox-main/src/DeskBox/Controls/WidgetShell.xaml)。

### L08 — 窄空间优先保留内容，操作进入更多菜单

- 常用操作适度显露，次要操作悬停显示；宽度不足时合并按钮，保留标题可读性。
- 按实际内容需求分配空间，提前预留操作宽度，避免悬停时标题跳动；不可仅缩小所有元素。
- 首次使用、键盘与触控需有可发现入口，不能只依赖悬停。
- DeskBox 参考：[WidgetShell.TitleStyle](DeskBox-main/src/DeskBox/Controls/WidgetShell.TitleStyle.cs)。

### L09 — 同一文件按浏览任务切换信息密度

- 图标模式突出图像和名称；列表模式突出名称、次级信息，并按空间展示日期、类型、大小。
- 图标与兜底符号占同一空间，异步加载不改变布局；名称优先，次级信息降低视觉权重。
- 长名称保留辨识信息，按需多行、完整名称提示与扩展名策略；不靠单一截断文本区分应用。
- DeskBox 参考：[FileItemSurface.xaml](DeskBox-main/src/DeskBox/Controls/FileItemSurface.xaml)。

### L10 — 设置页直接说明当前状态

- 设置行采用标题、简短说明/当前值和操作控件；无需进入二级页面就能了解当前配置。
- 卡片分组、折叠高级项、独立滚动和左侧导航降低信息密度；全局设置搜索和键盘区域切换方便定位。
- 外观配置提供预览与恢复入口；保存中、保存失败及不可用状态准确反馈。
- DeskBox 参考：[SettingsWindow.xaml](DeskBox-main/src/DeskBox/Views/SettingsWindow.xaml)、[FileWidgetSettingsSection](DeskBox-main/src/DeskBox/Views/SettingsSections/FileWidgetSettingsSection.xaml)、[AppearanceSettingsSection](DeskBox-main/src/DeskBox/Views/SettingsSections/AppearanceSettingsSection.xaml)。

### L11 — 批量整理先预览去向，再执行并保留恢复入口

- 目标格子与留在桌面的内容分区展示；用户能看懂哪些内容会去哪里并调整选择。
- 摘要和执行入口稳定保留；执行中显示进度，完成后展示成功、失败、重试与撤销。
- 从首次引导的简单分类统计发展为日常工作台时，先复用计划/结果模型，不把 UI 预览当作已执行。
- DeskBox 参考：[DesktopOrganizationTaskView](DeskBox-main/src/DeskBox/Controls/DesktopOrganizationTaskView.xaml)。

### L12 — 对象级状态反馈与主题可读性

- 区分悬停、选中、键盘焦点、处理中、拖拽、失败；局部状态标记说明操作已被接收。
- 键盘焦点独立于选中态，支持键盘打开、重命名、删除和取消；必要时向辅助技术暴露状态。
- 语义色、文字投影和主题遮罩保障壁纸上的阅读；高对比、降低透明度与减少动画优先于装饰。
- DeskBox 参考：[FileSurfaceContent.xaml](DeskBox-main/src/DeskBox/Controls/WidgetContents/FileSurfaceContent.xaml)、[WidgetShell](DeskBox-main/src/DeskBox/Controls/WidgetShell.xaml.cs)。

## 3. 同时保留的改进提醒

这些是上一轮对 DeskBox 的静态观察，不自动等同于 s-Aura 当前存在同样问题。

| 编号 | 提醒 | 在我们系统落地时的要求 |
| --- | --- | --- |
| R01 | 快捷方式原子改写中断的恢复分支放宽 FileId 校验 | 替换后的文件必须有可验证凭据，不能只靠同卷、扩展名与长度认定归属；无法确认则保留文件。 |
| R02 | 增长的渲染前缀不等于长期有界视口 | 对实际视口及附近保留图像；列表完整可达，不能用固定截断掩盖性能问题。 |
| R03 | 完整合并中重复 IndexOf/Move 可能 O(N²) | 用稳定索引、集合差异与批量提交减少重复扫描；万级目录测试包含反序与外部批量变化。 |
| R04 | 原图标坐标账本没有显示器/DPI 上下文 | 坐标带坐标系与屏幕身份；区分恢复成功、屏幕缺失、放弃，不把未恢复伪装成功。 |
| R05 | STA 等待超时不意味着 worker 已停止 | 有界队列、过期请求检查和写入前校验；需硬隔离的 Shell 提取放入可终止代理进程。 |
| R06 | 原生坐标写接口成功不代表实际落点正确 | 回读实际位置，允许网格对齐误差，再提交已恢复状态。 |
| R07 | 源码字符串测试不能证明真实 UI 行为 | 保留结构约束，但补纯逻辑/故障注入/Windows 集成测试。 |
| R08 | partial/大文件分拆不必然降低共享状态耦合 | 按枚举、图像调度、传输、布局与窗口生命周期收紧接口；不做无关整体重写。 |
| R09 | 透明背景及鲜艳壁纸降低辨识度 | 提供更实的背景，检查深浅/高对比主题、长文本与复杂壁纸。 |
| R10 | 悬停入口与名称截断影响发现和辨识 | 重要入口可由键盘/触控访问；名称可展开或提示，必要时保留扩展名。 |

R01 的原分支见 [DeskBox MatchesSnapshot](DeskBox-main/src/DeskBox/Services/DesktopOrganizationTransaction.Restore.cs)；它支持正常中断恢复，但尚未实机验证后来替换文件的场景。本次不修改上游。

## 4. s-Aura 逐项可行性

### 4.1 总体结论

L01–L12 的设计目标均可用当前 Rust + React/TypeScript/CSS + Tauri 实现。已有能力应复用，缺口按模块补齐；不能把“可实现”写成“现在已经具备”。

默认原生桌面优先在 Rust 实施，设置和搜索优先在 React 实施；WebView 桌面回退共享契约但需另行接线。无需换成 C#、WinUI 3 或 .NET。WinUI 控件的像素级外观、Mica/Acrylic 的具体实现与 Native AOT 运行时不能宣称原样等价，目标是相同的交互效果、可靠性和可读性。

### 4.2 逐项对照表

| 学习点 | 当前核实的基础与缺口 | 现有语言内的实现路径 | 可行性与影响范围 |
| --- | --- | --- | --- |
| L01 文件/状态/呈现分离 | 普通栏的有序 `items` 保存归属，`portal_path` 映射真实目录；原生 Model 保留有效项顺序。DesktopItem 缺文件版本、大小和日期。 | Rust 提取纯对账策略与可空元数据；TS 同步 IPC 类型。普通跨栏只改归属，传送门操作明确为真实文件操作。 | 已有基础，可增强；影响 config/model/enumerate/IPC，不需改变普通整理语义。 |
| L02 异步补图标 | 启动建窗前与 `fetch_missing_icons` 同步逐项等待 Shell；传送门枚举异步带 epoch，提图仍同步等待。搜索已有可视区提图。 | Rust 新增 IconReady 事件与有界调度，先画 fallback，再按视口优先提图；使用文件版本、规格与 generation 验证。TS 回退补 pending/尺寸/version 键。 | 可实现，优先级高；必须改默认 native 管线，只改 iconStore 无法改善主桌面。 |
| L03 缓存/隔离 | 存在 Shell PNG、原生 raw、D2D 位图缓存；缺统一字节预算与逐文件版本键。图标目前 ICONONLY，Shell handler 在宿主内执行。 | Rust 为 raw/GPU 层设置预算、淘汰、请求合并和失败冷却；媒体/文档缩略图新增独立策略；按需设计同一 Rust exe 的 helper 模式或 Rust helper 二进制。 | 可实现，缓存增强为中等范围，缩略图和进程隔离为新增模块；打包和协议需同步设计。 |
| L04 监控/权威快照 | notify 浅层监控、500ms 防抖、目录引用计数与传送门失效恢复已有；桌面只 diff added/removed，renamed 固定空，枚举失效不能和空目录区分。 | Rust 返回分源 SnapshotStatus，保留未确认丢失项；补 updated/renamed、最大防抖等待和溢出兜底，批量变更一次提交。 | 可实现，优先级高；影响枚举、watcher、Model 与 IPC 事件，需兼容旧调用方。 |
| L05 决策/执行/回执/撤销 | 拖拽纯决策、全 payload 卷语义、IFileOperation 实际目标回执、异步 OLE 完成责任已有；回执主要在内存，未见应用自有持久化文件历史/身份化撤销。 | Rust 统一 TransferIntent，复用真实回执。先为逻辑归属操作记录前后布局；只有明确新增物理归档时才设计 FileId 凭据、journal、部分结果与重启恢复。 | 可实现；逻辑整理为中等范围，完整物理事务为大模块，不能只靠前端 Toast。 |
| L06 桌面/坐标/多屏 | 已用 IFolderView2 获取真实解析身份和物理屏幕坐标，负坐标可表达；幂等层级有基础。显示器指纹含名称和分辨率，离线栏会收养并 retire，缺每套拓扑档案。 | 保留现有桌面协作策略，增强稳定采样、generation、旧窗保留与结果验证；Rust 新增硬件身份和 topology profile。物理归档出现时再增加移动坐标账本。 | 可实现；多屏属于后端重点改造。当前普通分组不搬文件，不需要强行添加搬出/搬回账本。 |
| L07 通用格子外壳 | 原生 Renderer 已统一背景、标题、边框和内容，普通栏/传送门共用 FenceConfig；React Fence 也共享外壳。 | Rust 抽出公共标题布局/动作命中区/内容绘制接口；新内容复用同一外壳，React 回退保持对应结构。 | 已有基础，可渐进完善；无需重做引擎或引入全部天气/音乐业务。 |
| L08 窄空间动作区 | 已有标题省略、对称预留与右键菜单；未见按宽度合并的完整动作条。 | Rust 纯函数计算标题与按钮区域，宽时显示常用动作，窄时保留更多；命中测试共用结果。React 回退用容器宽度驱动布局。 | 可实现，范围较小；需同时保证键盘/触控入口可发现，避免缩放时抖动。 |
| L09 信息密度/占位 | 原生 icons/tiles 已有，tiles 主要是图标与单行名称；搜索行已有路径/大小/日期层级。格子 DesktopItem 缺这些元数据，默认 native 缺完整兜底图标。 | Rust/TS 添加可空元数据与详情模式；绘制同尺寸 fallback；名称优先，按宽度减少辅助列，完整名可提示。复用搜索的格式化和层级思想。 | 可实现，需前后端配合；不能把 tiles 菜单等同完整详情列表。 |
| L10 设置当前值/搜索/预览 | React 已有 SettingRow、SettingsCard、侧栏、保存状态、主题预览与窄窗布局；全局设置检索、广泛折叠和实际格子预览需新增。 | React 提取设置项元数据与搜索定位，闭合卡片显示摘要；保留 i18n。实际原生材质预览通过 Rust 参数/事件对齐，不能只展示 CSS 假预览。 | 大部分已有，可增强；主要在设置页面，真实材质预览涉及 native。 |
| L11 整理工作台 | 首次引导有规则命中数量/勾选，删除格子有快照撤销 Toast；一键整理直接执行，未见日常可编辑目标预览/完整结果工作台。 | React 新增日常整理窗口；Rust 提供逻辑分组计划、重验、执行、前后布局与撤销。物理归档作为独立后续功能，不混入第一版。 | 可实现，属于新增功能；保持用户文件位置，先完成逻辑整理闭环。 |
| L12 对象状态/主题/无障碍 | 原生悬停、选中、基础快捷键已有；启动失败主要写日志，缺局部忙态/失败标记/完整方向焦点。主题、纯色、减少动画已有，高对比与 UIA 不完整。 | Rust 增 focusedId、操作状态和局部绘制；React 增 roving tabindex/aria；高对比识别、语义色与遮罩两路径对齐。原生 UIA 由 Rust Win32 能力实现。 | 可实现；局部反馈为中等范围，完整原生无障碍需独立验证，不能声称纯 CSS 即可覆盖。 |

### 4.3 关键源码证据与复用入口

| 主题 | 当前代码 | 已核实事实 |
| --- | --- | --- |
| 默认运行路径 | [lib.rs](src-tauri/src/lib.rs)、[native/mod.rs](src-tauri/src/native/mod.rs) | native 默认启用，SAURA_WEBVIEW=1 回退；原生启动及补图标仍同步等待 Shell。 |
| 文件和归属模型 | [config/models.rs](src-tauri/src/config/models.rs)、[native/model.rs](src-tauri/src/native/model.rs)、[ipc/types.ts](src/ipc/types.ts) | 普通栏有序 ID 归属、传送门目录映射；DesktopItem 不含大小/日期/版本。 |
| 视口与 GPU 位图 | [native/render.rs](src-tauri/src/native/render.rs) | 跳过视口外绘制，D2D 位图以 ID 缓存；不能直接等同于有预算的图像生命周期。 |
| 搜索提图可复用思想 | [search/AppIcon.tsx](src/windows/search/AppIcon.tsx)、[search/FileResultRow.tsx](src/windows/search/FileResultRow.tsx) | 可视区触发、128 项缓存、3 并发、pending 合并；搜索行已有详情层级。应补规格/version 与失败重试后再推广。 |
| WebView 桌面回退 | [iconStore.ts](src/stores/iconStore.ts)、[Fence.tsx](src/windows/fence/Fence.tsx)、[IconItem.tsx](src/windows/fence/IconItem.tsx) | icons 以 ID 为键，无统一 pending/预算，图标项有固定占位；不代表 native 同时具备这些机制。 |
| watcher 与枚举 | [watcher.rs](src-tauri/src/watcher.rs)、[shell/enumerate.rs](src-tauri/src/shell/enumerate.rs) | 事件聚合后重新枚举，桌面只算新增/删除；read_dir 失败直接返回，根目录状态未表达。 |
| Shell 线程与图像 | [shell/mod.rs](src-tauri/src/shell/mod.rs)、[shell/icon.rs](src-tauri/src/shell/icon.rs) | 共用一个 STA 消息泵，多数请求 rx.recv 无超时；IShellItemImageFactory 当前取 ICONONLY，缺隔离代理。 |
| 拖放已有保障 | [native/dragdrop.rs](src-tauri/src/native/dragdrop.rs)、[shell/folder_drop.rs](src-tauri/src/shell/folder_drop.rs)、[shell/drop_operation.rs](src-tauri/src/shell/drop_operation.rs)、[shell/transfer.rs](src-tauri/src/shell/transfer.rs) | 卷规则/修饰键、虚拟文件系统委托与真实完成责任已有，TransferObserver 只认实际目标。 |
| 原桌面坐标 | [shell/desktop_positions.rs](src-tauri/src/shell/desktop_positions.rs)、[native/free_desktop.rs](src-tauri/src/native/free_desktop.rs) | IFolderView2 正式接口读取实际桌面，显式手动拖动才提交位置；普通归组不需要物理迁移账本。 |
| 层级与多屏 | [desktop/window_layer.rs](src-tauri/src/desktop/window_layer.rs)、[desktop/click_through.rs](src-tauri/src/desktop/click_through.rs)、[desktop/fences.rs](src-tauri/src/desktop/fences.rs)、[commands.rs](src-tauri/src/commands.rs) | 有钉底/幂等判断，WebView 重建已有 generation 屏障；native 也需单独核对，不能用回退路径替代。 |
| 配置提交 | [config/store.rs](src-tauri/src/config/store.rs)、[config/mod.rs](src-tauri/src/config/mod.rs)、[config/layout_update.rs](src-tauri/src/config/layout_update.rs) | tmp/bak 与成功后更新内存已有；save_monitor_layout 先改内存再写盘，失败一致性需增强。WebView 分区更新已有独立准入。 |
| 设置和语言 | [settings/main.tsx](src/windows/settings/main.tsx)、[settings/settings.css](src/windows/settings/settings.css)、[theme/presets.ts](src/theme/presets.ts)、[i18n](src/i18n/index.ts) | 设置卡片、当前值、主题预览和响应式已有，语言选项保持现状；原生文案另走 Model::tr。 |
| 整理引导 | [onboarding/main.tsx](src/windows/onboarding/main.tsx)、[tray.rs](src-tauri/src/tray.rs) | 初始规则统计和一键整理入口已有，不是完整日常整理工作台。 |

### 4.4 建议的最小实施顺序

下面是实施建议，不是本轮已执行的代码变更。

**第一组：先补可靠性与性能基础（L01–L04、L12 的一部分）。**

- 建窗前不全量等图标；native 引入按视口优先的异步图像事件、规格/version/generation 检查。
- raw/GPU/前端图像分别计预算，隐藏/远离视口时释放，缺图先兜底再有限重试。
- 分源目录状态、同路径更新/改名和有界防抖；失败不当删除。
- 配置采用候选快照 → 验证并落盘 → 内存提交；保存失败可见且不污染权威状态。
- 暂不同时引入复杂缩略图、物理归档、组件生态或桌面 owner 架构更换。

**第二组：完善日常展示与逻辑整理闭环（L07–L12、L05 的逻辑部分）。**

- 原生通用标题/动作命中布局，窄宽度更多菜单；图标与详情视图；独立焦点和局部操作状态。
- 设置搜索定位、摘要折叠、主题/图标预览与可读性档位。
- 日常“逻辑整理”工作台：预览去向 → 调整选择 → 执行归属变更 → 结果与布局撤销；不搬动文件。
- shared plan 由 Rust 生成，React 与 native 使用同一事实；新增配置带默认值兼容旧 JSON，新增文本同时补中英文。

**第三组：多屏、隔离与高级文件操作（L03、L05、L06）。**

- 硬件身份和每套拓扑 profile，保留离线屏原布局，稳定观察/generation/旧窗保留/结果回读。
- Rust 图像 helper 隔离第三方 handler，协议版本、载荷上限、超时、合并、有限队列与退出回收。
- 若另行选择物理归档，再增加真实操作计划、文件身份回执、日志、恢复、冲突保护与坐标账本。先完成恢复可靠性，再把“可撤销”暴露给 UI。

### 4.5 模块与接口设计建议

- **枚举契约：** RootSnapshot 区分 SuccessEmpty、SuccessWithItems、Partial、Unavailable、AccessDenied；每个根目录独立携带状态与代际。未知状态保留旧项，只有权威成功快照允许清退。
- **图像契约：** 请求键含 item identity/path、文件版本、尺寸/DPI、图像模式；结果带 request generation、Ready/Fallback/RetryLater 状态及重试期限。图像解码/提取不持有 UI 状态锁。
- **展示元数据：** 新字段可空；未知大小/日期不能当作零值事实。展示 identity 不授权移动、覆盖或撤销文件。
- **逻辑整理契约：** 只读计划带计划 ID、基线 revision、来源集合与目标；执行重验 revision，冲突重新生成预览；撤销按当前 revision 决定能否应用或如何合并后续编辑。
- **文件事务契约（可选后续）：** 计划、实际完成结果、失败/跳过清单、FileId/卷身份、恢复日志分离；同名路径不是自动恢复权限。
- **布局契约：** hardware monitor identity 与 topology key 分离；每个 profile 保存坐标系和参考工作区；拔屏投影不能覆盖原始布局。
- **配置契约：** 单次提交成功后才更新权威内存；多文件一致性另设 journal/commit，不能把多个单文件 rename 当作一笔事务。

接口名称仅作方案表达，本轮未新增 Rust/TS 类型或更改 IPC。

### 4.6 逐项验收标准

| 学习点 | 最低可验证结果 |
| --- | --- |
| L01 | 普通跨栏拖动不改物理路径；映射不搬源文件；改名/刷新保留有效归属与顺序；跨屏不重复认领。 |
| L02 | 一个慢 Shell 图标不阻塞首屏与交互；快速切换目录/尺寸后旧结果不回写；共享请求不会被某个页面取消破坏。 |
| L03 | 万级浏览后 raw/GPU/前端图像总量受设定预算约束；同路径同大小替换仍更新；helper 卡死/崩溃时主桌面可操作且无孤儿进程。 |
| L04 | 公共桌面拒绝访问不影响个人桌面；目录离线不清空已有归属；连续写入有最大处理延迟；监控溢出、改名、更新与恢复有测试。 |
| L05 | 修饰键反馈与实际动作一致；冲突只认真实目标；部分成功清单准确；撤销不覆盖后续替换文件；物理事务重启恢复需故障注入。 |
| L06 | 同名目录/快捷方式与虚拟项正确区分；负坐标/自动排列受控；Explorer 重启、Win+D、壁纸引擎、拔屏重接、DPI/旋转与旧窗失败保持均有 Windows 验证。 |
| L07 | 普通栏、传送门、折叠和贴边状态共用一致外壳；绘制区域与命中区域一致；不破坏现有每屏窗口方案。 |
| L08 | 160px 最小栏宽、长中英文标题、徽标与缩放过程无重叠/跳动；更多入口支持键盘/触控。 |
| L09 | 无图/慢图/失败不改变格位；名称优先、缺失元数据不假显示；详情模式与原图标模式可切换，长名称可完整识别。 |
| L10 | 搜索能定位具体设置项；摘要/控件/预览一致；保存失败可见可重试；窄窗口与中英文布局无溢出，当前语言不改变。 |
| L11 | 预览不改文件/配置；执行使用重验后的计划；取消无副作用；结果区分成功/失败；布局撤销不动真实文件。 |
| L12 | 焦点与选中分离；键盘可进入格子并导航/启动；慢操作有局部反馈且不重复提交；复杂壁纸、深浅/高对比、减少动画下可读；原生 UIA 单独验证。 |

预算、延迟和帧率应先在目标机器测基线，再设验收阈值；本文不虚构性能数据或完成时长。

### 4.7 不应直接照搬的部分

1. DeskBox 增长的列表前缀不必复制：我们原生绘制已有视口裁剪，应该先改善同步提图与缓存。传送门现在最多 500 项，若扩大需分页或完整可访问设计，而非只调大常量。
2. DeskBox owner 模式不是必须替换项：当前层级已有幂等基础，先验证 Win+D/Explorer/壁纸场景再决定是否调整。
3. 普通栏逻辑归组不应直接改为托管目录搬迁；这会改变文件行为，需作为独立明确功能。
4. 不照搬快捷方式恢复的身份例外，不用显示名或仅长度/时间授权破坏性文件操作。
5. CSS 透明材质不等于原生 Acrylic；实际预览需对齐 Rust 的背景和 Win32 材质。
6. 新 helper 若仍是 Rust 不改变语言，但改变了进程/打包边界，应按独立模块交付验证。
7. 只在 React Fence 实现的新能力不能算默认原生桌面已实现；两条路径要注明覆盖状态。

## 5. 推荐阅读路线

1. 文件表示与手动排序：WidgetItem → WidgetManualOrderPolicy。
2. 首次显示与滚动加载：FileWidgetContentAdapter → ItemHydration → Windowing。
3. 外部新增/改名/删除：FolderWatcherService → SortingAndWatchers。
4. 拖入与撤销：TransferIntentEngine → OrganizerService → DesktopOrganizationTransaction。
5. 桌面与多屏：DesktopIconPositionService → DesktopIconPositionInterop → WidgetLayerService → WidgetTopologyLayoutService。
6. 界面优先学习：统一格子外壳 → 设置卡片与当前值 → 整理预览、结果与撤销。

## 6. 本次交付与验证

- 交付物为本文件，业务代码与用户配置不在修改范围。
- 可行性评估区分源码已有能力、设计上可实现、需要 Windows 环境验证，不能将方案写成已完成实现。
- 文档校验通过：12 个学习点、10 条改进提醒、12 行可行性对照与 12 行验收标准均已覆盖；58 个唯一的本地文件链接全部存在，无未完成占位。
- 本轮未构建、运行界面或执行业务测试；仅新增 Markdown 文档，实际实现与性能/故障/多屏验收仍应在对应代码变更时完成。
