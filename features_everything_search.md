# Everything 文件搜索

2026-12-16：在既有应用启动器的独立搜索窗口中接入文件与文件夹搜索。

## 使用

- 托盘“搜索”或原有快捷键呼出；空输入仍显示固定和最近应用。
- 2026-12-17 已加入快速/全盘切换与本机最近搜索记录，见 features_search_modes_history.md。
- 输入关键词进入“全部”，分别显示应用、文件夹与文件；“更多”进入对应分类。
- 文件和文件夹页每页 50 条，支持上一页/下一页与名称、修改时间排序；文件页额外支持大小排序。
- 普通关键词按名称/路径字面匹配，支持中文、空格和 Unicode 文件名。本阶段不解析 Everything 高级语法或搜索正文。
- 单击选择，双击/Enter 打开；复制路径和打开所在位置通过按钮或文件菜单触发。
- 文件夹显示路径，文件显示类型、大小与修改时间；未返回的元数据显示占位符。
- Everything 不可用时明确提示，并保留应用搜索；“重试”重新读取连接状态。

## 接入与边界

- 使用官方 Query2W Windows IPC 协议，复用本机运行的 Everything 索引；无需 ES、SDK DLL 或 HTTP 服务。
- 兼容要求为 Everything 1.4.1 及以上；本机验证版本为 1.4.1.1026。
- 字面关键词编码为 Unicode 正则码点，文件/文件夹过滤由后端固定，不会通过用户文本触发 content: 扫描。
- 独立消息线程执行查询，处理超时、过期回复和同分类请求替换；空闲按事件休眠。
- 空关键词不会查询全索引；每页上限 100，UI 默认 50。
- 搜索结果以有界 opaque-ID 表保存；打开、定位、复制、图标接口只接受已登记的结果 ID，并限制调用窗口。
- 应用查询与文件查询独立更新；过期页不会覆盖新关键词、分类或排序。
- 本阶段提供图标和系统默认打开，不读取文件正文，也不提供内容预览。

## 验证

在项目目录：

```powershell
pnpm build
node src/windows/search/model.test.mjs
node src/windows/search/fileModel.test.mjs
node scripts/test-launcher-runtime.mjs --everything
```

在 src-tauri/：

```powershell
cargo test --offline --lib -- --test-threads=1
cargo test --offline --lib everything::tests::real_everything_read_only_pagination -- --ignored --exact --nocapture
cargo test --offline --test embedded_pages
cargo build --offline --release
```

隔离 Wry 测试创建中文、空格、Emoji 文件名的临时测试数据，验证真实 IPC、63 个文件跨页、文件夹分类、排序、分组 UI、模拟不可用与恢复、剪贴板、定位和测试 EXE 打开。它不修改 Everything 设置；日志与截图存放在 .smoke-test/。

协议来源：https://www.voidtools.com/Everything-SDK.zip（ipc/everything_ipc.h、src/Everything.c）。

2026-12-16 验证记录：真实搜索与 UI 分组/分页/排序、模拟不可用/恢复、原生定位与测试 EXE 打开通过。系统剪贴板在独立诊断中持续返回拒绝访问；复制路径的实机验收尚未通过。可复用既有 .smoke-test/ 测试目录执行 `node scripts/test-launcher-runtime.mjs --resume <directory> --copy-only`，避免重做已完成的搜索与文件操作。
