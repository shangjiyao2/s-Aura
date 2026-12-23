# DeskBox 学习点：前两阶段实施记录

日期：2026-12-22。参考：[学习与可行性文档](deskbox_learning_and_feasibility_2026-12-22.md)。

> 2026-12-23：后续多屏记忆与 Shell 图像隔离已完成，见 [第三阶段实施记录](features_deskbox_stage3.md)。本文件保留前两阶段交付时的状态。

## 本轮边界

- 保留 Rust 原生桌面、React/TypeScript 设置和搜索、Tauri 及现有中英文语言选项。
- 普通栅栏只调整图标归属，整理预览/执行/撤销均不移动真实文件，文件夹传送门不参与逻辑整理。
- 多屏拓扑升级、Shell helper 进程隔离、物理归档和跨重启文件历史属于后续阶段，本轮未实现。

## 第一阶段：图标、刷新与保存

### 异步图标与缓存

- 原生窗口先创建，再显示固定格位的兜底图标；后台两条图标 STA 工作者独立于文件操作 Shell 线程。
- 按实际可视区域和相邻行取图，有界队列、重复请求合并、失败冷却和有限重试。
- 接收结果前核对文件版本、图标规格和代际，避免旧目录/旧尺寸的结果覆盖当前图标。
- 原生 raw 像素预算为 32 MiB / 512 项；D2D 位图为每个 Surface 16 MiB / 256 项，并解除视口外引用。预算不代表整个进程的 RSS 上限。
- React 桌面回退使用 3 并发 / 128 待处理请求 / 128 项 / 16 MiB 的展示缓存；尺寸、版本参与键，进入可视区才取图，旧结果不回写。
- Shell PNG 缓存也增加预算和文件版本键；图标 IPC 等待转到异步工作线程。

主要代码：[icon_pipeline.rs](src-tauri/src/native/icon_pipeline.rs)、[原生接线](src-tauri/src/native/mod.rs)、[render.rs](src-tauri/src/native/render.rs)、[iconCache.ts](src/stores/iconCache.ts)、[iconStore.ts](src/stores/iconStore.ts)、[shell/mod.rs](src-tauri/src/shell/mod.rs)。

### 可靠刷新

- 个人/公共桌面分别确认成功有项、成功为空、部分读取、不可用和拒绝访问。
- 失败或部分读取保留此前未确认丢失的项，整体 Shell 读取失败保留当前快照。
- 同路径元数据变化以 upsert 更新；仅使用 notify 明确给出的改名事件保留 ID 映射，不凭大小或时间猜身份。
- 防抖最长等待 1500ms，持续写入不会无限延后；原生和回退都在改名后保留归属顺序。

主要代码：[enumerate.rs](src-tauri/src/shell/enumerate.rs)、[watcher.rs](src-tauri/src/watcher.rs)、[layoutStore.ts](src/stores/layoutStore.ts)。

### 可靠保存

- 独占临时文件、sync_all、验证备份，再以 Windows 原子替换提交主文件。
- 备份/主提交失败时不污染权威配置；损坏主文件不覆盖仍有效的备份。
- 原生布局一次合并在线分区，候选成功落盘后才发布内存；失败回到已保存布局并显示提示。
- 保持旧 JSON 可读，新文件大小/日期/版本字段有默认值。

主要代码：[store.rs](src-tauri/src/config/store.rs)、[config/mod.rs](src-tauri/src/config/mod.rs)。

## 第二阶段：展示、搜索与逻辑整理

### 原生与回退展示

- 标题绘制和命中共用布局：宽栏显示更多与折叠，窄栏保留更多；标题空间固定预留。
- 更多菜单可切换图标/详情模式；详情显示名称、类型、大小和日期，缺失信息使用占位符，零字节不误作未知。
- 原生日期目前显示 UTC 日；React 使用现有本地化日期格式化。
- 独立键盘焦点、方向键导航、Tab 栅栏切换、上下文菜单键/Shift+F10；图标打开有局部忙态和可见错误，重复打开在处理中被拦截。
- 延续纯色/毛玻璃和现有主题，不把 CSS 示意预览声称为真实 WinUI 材质。

主要代码：[render.rs](src-tauri/src/native/render.rs)、[interaction.rs](src-tauri/src/native/interaction.rs)、[Fence.tsx](src/windows/fence/Fence.tsx)、[IconItem.tsx](src/windows/fence/IconItem.tsx)。

### 设置搜索与预览

- 设置顶部新增查找框，支持 Ctrl+F，按名称/说明/当前值检索并定位到实际设置项。
- 复杂卡片可折叠并显示摘要，定位时自动展开。
- 桌面设置提供图标/详情、尺寸、背景透明度示意预览；提示真实原生材质需在桌面观察。
- 新文案均补中英文，保持用户当前语言选择。

主要代码：[settingsSearch.ts](src/windows/settings/settingsSearch.ts)、[设置页](src/windows/settings/main.tsx)、[FencePreview.tsx](src/windows/settings/FencePreview.tsx)。

### 逻辑整理工作台

- 入口：设置 → 桌面整理 → 整理预览与撤销；原生更多菜单的“预览整理”也打开桌面设置。
- Rust 根据当前原生模型、规则和文件快照生成只读计划，显示目标组、保留在桌面的项与变更数量。
- 用户可取消目标组；排除项保留当前归属。修改选择后必须重新确认，应用时后端重验基线。
- 执行成功后显示结果与撤销入口。文件/布局/规则后续变化会拒绝旧计划或旧撤销，保护新编辑。
- 撤销状态保存在当前应用会话中，切换设置页不丢入口；关闭设置窗口或重启后暂不提供历史恢复入口。
- 需要默认原生桌面已就绪且桌面功能开启；纯浏览器预览只展示界面，不能操作配置。

主要代码：[organization.rs](src-tauri/src/native/organization.rs)、[OrganizationWorkspace.tsx](src/windows/settings/OrganizationWorkspace.tsx)、[commands.rs](src-tauri/src/commands.rs)。

## 验证与交付

- Rust 单元测试：252 项通过，0 项失败，6 项既有测试保持忽略。包含目录状态、改名、保存故障、GPU 预算、标题布局、详情命中、整理预览只读/过期拒绝/排除组/撤销保护。
- 前端回归：58 项通过，包含既有桌面回退回归、图标缓存、设置搜索、主题与搜索模型。
- pnpm build 通过；Windows 测试 EXE 的 Common Controls v6 清单接线已修正，并避免与正式 EXE 双重嵌入。
- 已检查设置页 960px 深色、320px 浅色、外观页浅色离屏截图；实际点击搜索“透明度”能定位到“栅栏与图标”。截图位于 [.smoke-test](.smoke-test)。
- Release 构建通过，独立验收包为 [deskbox-stage12-20261222.zip](dist-portable/deskbox-stage12-20261222.zip)，解压目录内附使用说明与 SHA256。可执行文件 6,097,408 字节；复制后校验一致。
- 可执行文件 SHA256：D2E55C3B28854B74D3B659C2BC0AB8E098B91737CA6ED667F06A755641D9356E。
- 未替换或重启当前运行的应用，未修改当前用户配置。试用前需先从旧应用托盘退出，避免单实例机制聚焦旧版本。
- 尚未执行真实桌面的长期内存基准、慢/卡死 Shell 扩展实测与所有 DPI/多屏组合；新增图标线程隔离不等于进程级崩溃隔离。
- 一处额外图标版本校验测试的编辑因 Cindy 授权等待超时未执行，未自动重试；已实现的内联版本/规格/代际校验保留，其他上述测试均实际执行。
