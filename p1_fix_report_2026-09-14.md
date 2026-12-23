# s-Aura 1.2.1 · P1 修复记录（2026-09-14）

- 目标：修复 [2026-09-13 全量审查](code_review_2026-09-13.md) 中的 **14 项 P1**，不扩修独立 P2/P3。
- 状态：**14 项 P1 已完成源码修复、集成复核和自动化回归**。复核发现的拖放延迟菜单、传送门重建请求复用、旧页面回写及布局/重命名集成缺口已一并处理。
- 结论边界：未遗留本轮确认的 P0/P1；这不是正式发布/全量真机验收结论，真实 Shell/OLE、多屏及第三方应用仍按第 4 节验证。
- 基线：当前目录不是 Git 仓库。修改前核对了 64 个源码/构建文件，并保存 66 个文件的快照（含原审查报告、功能清单）。
- 版本及依赖：维持 **1.2.1**，不安装/升级依赖，不发布，不替换运行中的便携版。
- 证据目录：[`.smoke-test/p1-fixes-20260914/`](.smoke-test/p1-fixes-20260914/)。原审查证据保持原样，不用旧源码哈希校验器验收新补丁。

## 1. 修复对应表

| ID | 修复内容 | 主要变更位置 | 回归覆盖 |
| --- | --- | --- | --- |
| <a id="fix-NC-01"></a>NC-01 | 绘制、命中、框选及重命名定位共享有效条目顺序；清理所有屏幕上的失效 ID | `native/interaction.rs`、`native/mod.rs`、`native/model.rs` | 失效 ID 不使可见图标与命中目标错位；跨屏清理保留有效顺序 |
| <a id="fix-NC-02"></a>NC-02 | 框选及选框裁剪到栏 body 与实际窗口视口；不命中完整视口以外的条目 | `native/interaction.rs`、`native/mod.rs` | 四边越界、滚动、部分可见条目、平铺行及窗口裁剪 |
| <a id="fix-NC-03"></a>NC-03 | 换目录清旧内容及交互；只有 Ready 条目可操作；全局请求序号跨删除、撤销、转换保持不复用 | `native/mod.rs` | 迟到成功/失败、重建同 ID 传送门、失效恢复 |
| <a id="fix-NC-05"></a>NC-05 | 删除/转换栏时清理选区、编辑、拖拽；破坏性操作前按当前来源栏重新校验成员 | `native/interaction.rs`、`native/mod.rs` | 旧 ID 即使仍存在于桌面快照，也不能被已删除/转换栏继续操作 |
| <a id="fix-LAY-01"></a>LAY-01 | native 默认栏禁止删除/转换；回退引擎删除后建立有效普通接收栏，撤销同时恢复默认引用 | `native/model.rs`、`native/mod.rs`、`layoutStore.ts`、`FenceCanvas.tsx`、`config/layout_update.rs` | 空/非空默认栏、丢失/传送门默认引用、撤销、副屏不改主屏引用 |
| <a id="fix-DND-01"></a>DND-01 | 使用本次 Drop 数据决定整批复制/移动，遵守修饰键与来源允许效果；不从已清空缓存推导效果 | `native/dragdrop.rs`、`shell/drop_operation.rs` | 同卷/跨卷、混合卷、Ctrl/Shift、来源效果限制 |
| <a id="fix-DND-02"></a>DND-02 | 同步操作等待真实回执；异步仅在源协商成功后使用 GIT、StartOperation、SetData/EndOperation；失败不确认成功 | `native/dragdrop.rs`、`shell/{drop_operation,transfer,ops,mod}.rs` | 缺回调、取消、子项失败、实际冲突目标、优化移动效果及完成时序 |
| <a id="fix-DND-03"></a>DND-03 | 明确区分拒收区域与裸桌面，加载中/不可用传送门、折叠栏、收纳条、Toast 不回退成桌面导入 | `native/dragdrop.rs`、`native/mod.rs`、`native/interaction.rs` | 区域分类、来源隔离、占位区域拒收 |
| <a id="fix-SHL-01"></a>SHL-01 | 验证完整多选的规范父项身份；同父保留父目录对象，跨父用绝对 PIDL 聚合，失败整批拒绝且可见提示 | `shell/{selection,menu,dragout}.rs` | 不同父目录同名条目、晚发现混选、聚合失败、解析/比较错误及资源释放 |
| <a id="fix-PKG-01"></a>PKG-01 | 独立唯一 staging、成功后发布版本 ZIP，只清理已验证属于本次的目录；不清空运行目录 | `scripts/package-portable.mjs` | 运行中 EXE、重复打包、每个失败阶段、符号链接/目录身份替换、配置与旧包保留 |
| <a id="fix-WIN-01"></a>WIN-01 | 每次重建使用唯一 generation label；全部 ready 后接管；已进入迁移阶段的失败代及旧页均退役并恢复系统桌面，禁止旧缓存回写 | `desktop/{fences,click_through}.rs`、`commands.rs` | label 不复用、ready 集合、失败清理、迁移后取消仍保留收养栏、授权 lease 覆盖完整提交 |
| <a id="fix-FB-01"></a>FB-01 | 每次对账/整理重读全局归属；本窗读写串行；初始化修复旧跨屏重复图标归属，冲突后重读重算；后端锁内检查跨屏认领 | `layoutStore.ts`、`config/layout_update.rs`、`config/mod.rs`、`commands.rs` | 副屏归属变化、迟到读取、本地并发修改、真实双线程认领只允许一方成功 |
| <a id="fix-FB-03"></a>FB-03 | Shell 必须确认 PostRenameItem 及实际目标路径后才返回成功；前端提交实际目标，移除全局反向回滚，处理在途竞争 | `shell/{ops,transfer,mod}.rs`、`commands.rs`、`src/ipc/index.ts`、`IconItem.tsx`、`layoutStore.ts` | 同名目标失败/取消、实际冲突目标、目标新建、重复提交、watcher 先到、手工栏位置及隐藏扩展名 |
| <a id="fix-FB-04"></a>FB-04 | 权威配置/屏幕读取失败时禁止初始化迁移及保存；入口提供错误和重试；清退只提交一次且后端拒绝清退在线屏 | `main.tsx`、`layoutStore.ts`、`config/layout_update.rs`、`commands.rs` | 读取/保存故障、非法快照、重复初始化、重试、断屏重连、失败持久化不改内存 |

Rust 简写路径相对 `src-tauri/src/`；`layoutStore.ts` 在 `src/stores/`；其余 TSX 在 `src/windows/fence/`。

## 2. 关键行为与安全边界

### 2.1 拖放完成不是“已入队”

- 同步源：菜单选择与文件操作都在 Drop 返回前完成，不提前宣称 COPY/MOVE。
- 异步源：仅在 `IDataObjectAsyncCapability.GetAsyncMode` 为真、`StartOperation` 成功后提前返回；只通过 GIT cookie 跨线程，避免把 apartment-bound COM 指针标成 Send。
- 执行层核对 `GetAnyOperationsAborted` 及逐项回执，返回 Shell 实际生成的路径，不猜测冲突改名后的路径。
- 已由目标完成物理移动属于 **optimized move**：`Performed DropEffect=NONE`、`Logical Performed DropEffect=MOVE`，不再返回 MOVE 要求源再次删除。
- 文件夹拖到空白桌面的菜单已纳入同步流程：根据来源效果显示“复制到桌面”或“移动到桌面”；取消返回 NONE；创建传送门只建立目录引用，不宣称发生文件传输。
- GIT 的固定 CLSID 已从本机 Windows SDK `Uuid.Lib` 核对，改用 GUID 值，避免 staticlib 构建要求额外打包 `uuid` 静态库；修正后完整测试与 Release 构建均通过。
- 排队失败/异步 token 丢弃会取消完成责任。部分失败不作整体成功回执；这不等于能事务性撤销 Shell 已经完成的部分文件操作。

依据：[Microsoft · Handling Shell Data Transfer Scenarios](https://learn.microsoft.com/en-us/windows/win32/shell/datascenarios)，本地保存了相关文档正文供复核。

### 2.2 默认栏与布局归属

- 原生路径选择最小风险策略：默认“未分组”栏不可删除/转换，模型层也拦截，不能只依赖菜单置灰。
- 回退路径保留原有删除交互，但必须先建立有效普通接收栏；Undo 快照包括默认栏 ID。
- 后端在同一布局锁内验证、持久化、提交内存；外部屏幕身份查询失败时拒绝写入，而不是把失败解释为“屏幕全离线”。
- 只有可信当前主屏可更改全局默认栏 ID，且必须指向该主屏的普通栏；副屏携带的迟到默认引用被忽略。
- 原生逐分区内部保存保留原有入口，新校验用于 WebView 提交，避免对原生迁移中的暂态作错误拒绝。

### 2.3 窗口切换失败与布局写入

- 新代获准写入前发生构造失败，可保留尚未失效的旧代。
- 新代已进入初始化/迁移阶段后发生取消、超时或激活失败，不能直接恢复旧页面的写权限：其缓存可能缺少已经收养到主屏的栏。
- 此时保留权威配置、撤销两代写权限、退役两代页面并恢复系统图标；下一次重建或重启用新页面加载配置。不把旧配置快照覆盖回去。
- `with_layout_write` 持有授权 lease 直到同步保存完成；统一锁顺序为 writer barrier → layout。所有窗口/显示器查询在 lease 之前完成，锁内不调用窗口/COM API。

### 2.4 安全打包

- 每次创建项目根目录下唯一 staging，成功归档后只发布版本 ZIP。
- 不清空 `dist-portable`，不把正在运行的 `dist-portable/s-Aura/` 当作 staging，不覆盖其中 EXE/config。
- 清理前校验绝对路径、realpath 和目录身份，只清理本次拥有的 staging。
- 本轮只运行注入 I/O 的 mock 测试；测试会拦截真实文件写入/删除和子进程启动，**没有实际执行打包脚本**。

## 3. 最终验证

| 验证 | 结果 | 边界 |
| --- | --- | --- |
| Rust 库完整测试集 | **95/95 通过** | 含 11 项同 STA COM 协议测试；其余覆盖模型、归属、回执及窗口状态机 |
| WebView 回归 | **50/50 通过** | 内存执行生产 Store/组件，包含双 Store 初始化顺序和错误注入，不启动真实 WebView |
| 打包安全回归 | **22/22 通过** | 假文件系统及子进程拦截，无真实打包/删除 |
| `npm run build` | 通过 | TypeScript 检查及 Vite 三入口生产构建 |
| Rust `check --offline --locked` | 通过 | 使用现有依赖缓存，无安装/升级 |
| Rust Release 构建 | 通过 | `cargo build --offline --locked --release`；只生成 target 产物，不打包/部署 |
| Rust `clippy --all-targets --no-deps` | 通过，9 条既有非阻断警告 | 未机械扩大范围去重构旧类型/写法；不将警告算作新的业务缺陷 |

所有数字为主线程最终重跑结果，不以“编译成功”替代实际执行测试。日志与快照见证据目录。

可复跑命令（项目根目录）：

```powershell
node --test --test-reporter=spec scripts/test-p1-webview.mjs
node --test scripts/test-p1-package.mjs
npm run build
cargo check --offline --locked --manifest-path src-tauri/Cargo.toml
cargo test --offline --locked --lib --manifest-path src-tauri/Cargo.toml
cargo clippy --offline --locked --all-targets --no-deps --manifest-path src-tauri/Cargo.toml
cargo build --offline --locked --release --manifest-path src-tauri/Cargo.toml
```

不包含 `node scripts/package-portable.mjs`、应用启动或真实文件操作。Rust 测试包含模型/回执测试及 11 项同 STA 内存 COM 假对象 + 真实 GIT 协议测试；不覆盖跨 STA/进程封送或真实文件操作，不能替代 Windows Shell/OLE 真机验收。

## 4. 发布前人工验收清单（本轮未执行）

应在测试机及隔离测试资料中执行，不直接用用户真实桌面文件做破坏性测试：

1. **选择与默认栏**：失效 ID、滚动/四边越界框选、换目录立即按 Delete/F2、删除/转换栏后的旧选区；默认栏删除/撤销及新增文件归位。
2. **传送门生命周期**：慢枚举时换目录、删除后撤销、转换后再转换；确认旧成功/失败结果都不恢复旧目录内容。
3. **OLE 与 Shell**：Explorer 及临时导出源、同/跨/混合卷、Ctrl/Shift、COPY-only 源；冲突、取消、只读/拒绝访问、部分失败；确认不发生二次源删除。
4. **文件夹菜单**：打开菜单后取消、选择目录引用/复制/移动、菜单期间窗口重建；复制来源不能被改成移动。
5. **跨父多选**：用户/公共桌面与其他目录同名文件一起操作；上下文菜单、复制、第三方拖出；聚合不支持时整次拒绝且明确提示。
6. **WebView 多屏**：冷启动、DPI/主屏变化、连续重建、断屏重连、页面加载失败/30 秒超时；检查 label、映射、可交互性、旧页迟到保存与布局回退。
7. **回退故障注入**：权威读取失败、保存失败、跨屏同时认领、重命名冲突/取消、watcher 抢先返回及目标新建；检查没有覆盖其他文件归属或清退在线屏。
8. **打包实测**：在另外的干净副本中预置 config 和旧 ZIP，保持旧程序运行，重复打包及模拟归档失败；验证配置和旧包不丢失。此步骤不属于本轮自动化执行。

## 5. 影响范围与未扩修项

- 变更共 25 个业务/构建/测试文件（17 个修改、8 个新增），另更新原两份文档并新增本记录；证据快照/日志单独存放。
- 不改设置/规则数据结构、版本或依赖；不操作现有便携实例；生成物不等于已安装/已发布版本。
- 原 P2/P3 记录保留。普通栏按实际落点屏幕分派、桌面导入返回真实路径等是本次 P1 调用链的耦合修正，不据此宣称 DND-04、SHL-02 等完整问题已独立验收关闭。
- WATCH、其他多屏主屏尺寸耦合、回退未实现的传送门功能、更新解析器、其他设置/存储并发等不在本轮扩修范围。原生乐观重命名 UI 的独立 NC-10（P2）也未扩修；共享 Shell 成功回执变严格不等于该 UI 问题全部解决。
