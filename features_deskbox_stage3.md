# 第三阶段：多屏记忆与 Shell 图像进程隔离

日期：2026-12-23。沿用 Rust 原生桌面、Tauri、React/TypeScript 和现有中英文语言选择。参考：[学习点与可行性](deskbox_learning_and_feasibility_2026-12-22.md)、[前两阶段](features_deskbox_stage12.md)。

> 后续独立物理归档见 [第四阶段实施记录](features_physical_archive.md)。本文件保留第三阶段交付时的范围。

> 多屏回切保留最新栅栏编辑及 GDI 失败释放的修复，见 [四项代码审查修复记录](code_review_fixes_2026-12-23.md)。拓扑档案现在只恢复几何，不覆盖实体与图标归属。

## 多屏记忆

- 默认 Rust 桌面使用稳定屏幕身份，优先读取 EDID 的厂商/产品/有效序列号，缺少有效序列号时使用 Windows 设备接口，最后回退到设备名。分辨率不参与新身份键。
- 每套屏幕组合有独立布局档案，记录各屏工作区、缩放、坐标原点、栅栏归属与默认栏。屏幕排列顺序不影响组合键；同型号屏幕按独立身份区分。
- 拔屏时保留原组合档案，当前视图将失去屏幕的栏临时迁到主屏。接回已知组合后恢复其原始布局。
- DPI、旋转或分辨率变化时，按每块屏幕自己的逻辑工作区计算坐标，并钳制到可见范围；保存参考尺寸和位置，避免临时缩小工作区永久破坏原排版。
- 不同 DPI 屏幕按其实际缩放请求图标，并校验请求规格与当前可视区，避免副屏复用主屏的错误尺寸。
- 新增 Layout.topology 字段有 serde 默认值；旧“设备名|分辨率”分区用于首次迁移，原 JSON 仍可读取。旧客户端普通布局提交不会清掉拓扑档案。
- 档案最多保存 32 套组合，保留当前组合并按最近使用淘汰其他档案。当前视图保持图标单一归属。

主要实现：[topology.rs](src-tauri/src/config/topology.rs)、[monitors.rs](src-tauri/src/desktop/monitors.rs)、[model.rs](src-tauri/src/native/model.rs)。

## 窗口切换与失败保护

- 显示通知由有限后台观察确认稳定，按 generation 拒绝过时结果。
- 在隐藏状态准备全部新窗口及 D2D Surface；再次确认拓扑和代际，布局保存成功后才替换旧窗口。
- 枚举失败、窗口/Surface 不完整、拓扑又变化或落盘失败时，只清理本次候选窗口，保留旧窗口和已保存布局。
- 新窗口注册标签包含代际，旧窗口按句柄注销，不清空整批新注册。显示器变化最多有限重试，后续新通知仍可重新处理。
- 屏幕切换成功后使旧整理预览和撤销凭据失效，避免相同屏幕组合下的 DPI 变化重放旧坐标模型。

主要实现：[native/mod.rs](src-tauri/src/native/mod.rs)、[click_through.rs](src-tauri/src/desktop/click_through.rs)。

## Shell 图像进程隔离

- 同一 exe 提供内部 helper 模式，在路径解析、日志、单实例、托盘、桌面接管和钩子初始化之前进入。helper 无可见窗口，复用 Rust 实现，无需附加运行时或安装新软件。
- 原生 raw 图标、React 回退、搜索与启动器的 PNG 图像入口均通过 helper。图像请求不占用文件操作及右键菜单的 Shell STA 队列。
- 协议版本为 1，输入 JSON 最大 96 KiB、输出最大 4 MiB；响应核对请求 ID、版本、图像尺寸和像素长度。文件版本检查在 helper 内完成。
- 正常图像请求总等待上限为 2500ms，同时最多两条 helper 进程。超时、异常退出和过大/损坏输出返回可重试失败，继续使用既有占位与冷却机制。
- 标准输入与输出均在后台处理，超时覆盖 helper 不读输入、读取挂起及提取挂起等阶段；超时后终止、等待退出并回收读写线程。
- helper 加入 Windows kill-on-close Job。父进程退出时，操作系统回收该 Job 中的进程，避免残留代理。
- 本轮是图像提取的故障隔离；文件启动、右键菜单与文件操作沿用原有 STA。helper 继承当前用户权限，不是额外权限沙箱。

主要实现：[image_proxy.rs](src-tauri/src/shell/image_proxy.rs)、[icon.rs](src-tauri/src/shell/icon.rs)、[icon_pipeline.rs](src-tauri/src/native/icon_pipeline.rs)、[main.rs](src-tauri/src/main.rs)。

## 验证

- Rust 单元测试 265 项通过、0 项失败、6 项既有测试保持忽略。覆盖旧 JSON、旧指纹迁移、拔屏/接回、同型号不同身份、DPI/旋转往返、参考几何、档案数量上限、图像协议与载荷验证。
- [test-display-identity.mjs](scripts/test-display-identity.mjs)：只读核对本机两块活动显示器的身份和工作区，两次采样一致，不创建桌面窗口或写布局。
- [test-shell-image-isolation.mjs](scripts/test-shell-image-isolation.mjs)：正常协议与真实系统图标、过期源版本、非法输入、提取挂起、helper 不读输入、异常退出、超大输出、后续恢复，以及父进程退出后的子进程回收。
- 前端 58 项回归与 pnpm build 已通过，语言资源及前两阶段 UI 保持现状。
- Release 构建通过。最终 Release 上的两项真实诊断也通过：进程故障与回收测试、本机两块活动屏幕的只读身份检查。
- 独立验收包：[deskbox-stage3-20261223.zip](dist-portable/deskbox-stage3-20261223.zip)，目录内附 README 与 SHA256。可执行文件为 6,212,608 字节，复制后校验一致。
- SHA256：59F1B5821F8BD37D32262E78AFFFE9DB972A76177A1E3D0E77E1D0A706AEEF92。
- 未替换当前运行版本，未修改当前用户配置或替用户拔插/调整屏幕。

## 验收边界

- 新多屏档案优先覆盖默认原生引擎；SAURA_WEBVIEW=1 的旧回退桌面继续沿用其原多屏路径，拓扑字段受保存保护，但不宣称回退层具备同等的新档案恢复。
- EDID 无有效序列号时，设备接口身份可能随接口/扩展坞变化；身份冲突或无法确认时保留旧窗口，不凭型号猜测。
- 已完成模拟拓扑与本机只读身份检查；尚未实际拔插显示器或替用户切换 DPI，也未覆盖所有扩展坞、虚拟屏、休眠和壁纸引擎组合。
- 不包含物理归档、文件移动坐标账本、跨重启文件撤销历史或其他组件生态扩展。

试用建议：先退出旧应用，使用独立目录启动；备份配置后测试双屏布局、拔屏、单屏调整、接回与 DPI 往返。普通整理继续只调整图标归属。
