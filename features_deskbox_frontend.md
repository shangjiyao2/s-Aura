# DeskBox 展示与交互迁移

日期：2026-12-23。

## 已确认范围

- 保留 s-Aura 的功能、Rust/React/TypeScript/CSS/Tauri 技术栈、现有 IPC 和配置契约。
- 对照 DeskBox 的现有控件，迁移对应栅栏、设置、引导、整理及归档页面的显示与交互。
- 搜索窗口、搜索引擎、快捷键、匹配、历史和搜索设置逻辑保持原样。
- 不加入天气、音乐、待办、随记、剪贴板或其他 DeskBox 独有业务。
- Rust 只修改 `src-tauri/src/native/render.rs` 中的绘制和与绘制同源的标题布局；文件处理、桌面管理、整理、归档和存储逻辑不迁移。

## 对照及结果

| DeskBox 来源 | s-Aura 对应结果 |
| --- | --- |
| `Controls/WidgetShell.xaml`、`WidgetShell.TitleStyle.cs` | 标题左侧标识与名称，固定预留操作区，悬停/焦点显示折叠，窄栏使用更多入口；原生和 WebView 同步调整。 |
| `Controls/FileItemSurface.xaml` | 图标和兜底共用固定槽位；详情优先显示名称，420/520/620px 逐步显示日期/类型/大小，完整名称提示和独立焦点保留。 |
| `Views/SettingsWindow.xaml`、`Styles/SettingsOverviewResources.xaml` | 单画布、顶部查找、28px 标题、14/12px 设置文字、64px 行、6px 卡片圆角；小屏抽屉、中屏48px图标栏、大屏260px导航。 |
| `Views/SettingsWindow.KeyboardNavigation.cs` | 设置查找支持方向键/Enter定位/Escape清除；F6/Shift+F6在查找、导航和内容间切换；导航方向键只移动焦点。 |
| `Controls/DesktopOrganizationTaskView.xaml` | 目标卡片、数量、独立保留区及摘要执行栏；继续提交原后端计划ID并保留确认、过期保护、执行结果与撤销。 |
| `Views/OnboardingWindow.xaml` | 双栏演示、独立滚动、返回、步骤点及固定操作栏；保留原三步与完成接口。 |

## 关键保护

- 栅栏管理菜单改为真实按钮，支持方向键、Home/End、Enter及Escape，限制在窗口可见区域内。
- 菜单关闭仅在焦点仍属于菜单或落回页面背景时返回原控件；点击其他图标不会把选择抢回旧图标。
- WebView详情将桌面时间戳的秒转换为毫秒，并使用当前界面语言格式化；搜索模块自身的日期格式化保持原样。
- 设置及引导的浏览器预览不提交桌面配置；归档操作仍使用既有物理操作说明、明确确认与后端凭据。
- 未安装依赖、修改版本号、启动试用EXE、替换运行中的应用或更改用户配置。
- 开始时已有的图标显隐修复文件保持原状，不计入本轮前端修改。

## 验证

- `pnpm build` 通过。
- 前端回归64项通过，包括新增菜单焦点、详情时间、标题溢出和导航边界；既有搜索回归全部通过。
- `cargo test --offline --lib`：302通过、0失败、6项既有测试忽略；原生绘制相关9项通过。
- `cargo test --offline --test embedded_pages` 通过，确认设置、引导、栅栏和保留的搜索页及引用资源均嵌入生产上下文。
- `git diff --check` 通过。
- 检查搜索源目录、search.html、IPC、存储和后端搜索相关文件，未产生本轮改动；共享主题preset未修改。
- 960×760深色设置、320×760浅色设置已截图检查；设置查找“透明度”通过键盘定位到桌面外观。
- 浏览器中的实际栅栏组件通过独立内存样本检查：660px详情无横向溢出、日期显示2026/12/23、128px标题只保留更多按钮。样本不调用文件操作。
- 引导的前进和返回已通过浏览器观察。部分引导/栅栏截图工具超时，未把未取得的截图作为视觉验收证据；原生桌面未接管当前桌面实测。

截图与内存样本位于 `.smoke-test/deskbox-ui/`。

## 交付

Release构建通过。独立试用目录：`dist-portable/deskbox-ui-20261223/`。压缩包：`dist-portable/deskbox-ui-20261223.zip`。其中README说明使用范围、启动方式及验证结果，SHA256用于核对EXE。

EXE为6,350,336字节；复制后SHA256一致：`D3CC78A757D840BE0850FFD08351A99DD359BA2EEBC6F64A31A691A80979E572`。

压缩包为3,016,329字节；已回读确认包含EXE、README与SHA256三项，未夹带用户配置。
