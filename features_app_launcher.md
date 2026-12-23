# 应用启动器（首阶段）

2026-12-16：实现独立应用搜索窗口。后续同日已接入 Everything 文件与文件夹搜索，见 `features_everything_search.md`。

## 使用

- 托盘菜单“搜索”，或 `Ctrl+Alt+Space` 呼出；重复呼出聚焦同一个窗口。
- 首页显示固定应用和最近使用应用；最近列表不重复显示固定项。固定顺序按加入首页的先后保留。
- 输入应用名称或手动别名搜索；支持中文、英文和普通文本匹配。匹配优先级为完全匹配、前缀匹配、包含匹配，再考虑固定和打开记录。
- 单击选中，双击或 Enter 启动。方向键选择；Esc 依次关闭菜单、清空输入、关闭窗口。
- 图钉固定/取消固定；应用操作菜单可编辑别名、隐藏。右上角设置可恢复隐藏应用和修改快捷键。
- “添加应用”使用原生文件选择框，支持 EXE 和 LNK，添加后自动固定。

## 来源和边界

- 枚举 Windows AppsFolder、当前用户和公共开始菜单，以及当前用户和公共桌面顶层的 LNK 快捷方式，排除已知文档、文件夹和失效的 EXE 快捷方式。桌面快捷方式与开始菜单指向同一应用时合并入口，桌面显示名保留为别名。
- 保留原 LNK 作为启动入口，避免丢失参数和工作目录；商店应用按完整 AUMID 激活。
- 去重保留不同参数、工作目录和包内入口。显示名相同不代表同一个应用。
- 常用记录仅来自 s-Aura 成功提交的应用启动请求；启动失败不记次数。
- 不读取 Windows 全局使用记录；应用名称和别名支持拼音全拼与首字母搜索（见 `features_search_pinyin_desktop_apps.md`），不提供正文搜索或文件预览。

## 生命周期和配置

- 搜索窗口按需创建，关闭销毁 WebView；后台应用目录仍可用于再次唤起。
- 目录异步刷新；查询使用缓存。图标按可见项提取，前后端缓存和前端并发均有上限。
- 快捷键由独立消息线程持有，窗口关闭后仍有效；注册冲突保留原设置，退出释放注册。
- `config/launcher.json` 保存固定顺序、别名、隐藏项、自定义应用和打开记录。
- `config/search-hotkey.json` 保存快捷键；`cache/launcher-apps.json` 可重新生成。
- 目录刷新失败保留原缓存和用户偏好。

## 验证

```powershell
pnpm build
node src/windows/search/model.test.mjs
```

在 `src-tauri/` 中运行：

```powershell
cargo test --offline --lib -- --test-threads=1
cargo test --offline --test embedded_pages
cargo build --offline --release
```

真实 Wry/IPC 联调：`node scripts/test-launcher-runtime.mjs`。它在 `.smoke-test/` 创建隔离配置和合成 EXE/LNK，打开专用测试窗口，验证真实启动参数、工作目录、打开记录、快捷键冲突、窗口销毁/重开、深浅主题和小窗口布局；不接管桌面，也不打开用户应用。截图、日志和结果保存在该次测试目录。
