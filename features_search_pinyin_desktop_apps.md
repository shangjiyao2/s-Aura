# 拼音搜索与桌面快捷方式应用

2026-12-18：搜索窗口加入拼音搜索，并补齐桌面快捷方式作为应用来源。解决“钉钉”只存在于桌面快捷方式、不在开始菜单和 AppsFolder 中导致搜索不到应用的问题。

## 使用

- 应用名称、手动别名和桌面快捷方式显示名支持拼音全拼及首字母：`dingding`、`dd`、`钉钉` 均可找到钉钉；`weixin`、`wx` 可找到微信。
- 支持多音字的常见读音组合，查询为至少两个 ASCII 字母时生效；全拼精确、全拼前缀、首字母精确、首字母前缀依次优先，直接文本匹配始终排在拼音匹配之前。
- 快速模式的桌面文件、文件夹名称同样支持拼音全拼与首字母；全盘模式仍由 Everything 按字面执行，不扩大为全盘拼音扫描。
- 应用来源新增当前用户桌面和公共桌面顶层的 LNK 快捷方式；与开始菜单、手动添加的同一入口按原有身份规则去重，开始菜单入口优先并保留桌面显示名为别名。
- 历史记录、固定、隐藏、别名、排序和分页行为保持不变。

## 存储与边界

- 应用目录继续由 `cache/launcher-apps.json` 缓存，桌面扫描只读取顶层 `.lnk`，不递归目录、不跟随符号链接，最多读取 20000 个条目。
- `config/launcher.json` 中的桌面应用偏好与开始菜单应用共用同一套结构；来源字段新增 `desktop`，旧缓存仍可读取。
- 拼音词典随前端资源内置（`pinyin-pro`），不访问网络；应用拼音结果按名称缓存并设置上限，不写入用户配置。
- Rust 桌面匹配使用 `pinyin` 库处理名称，不读取文件正文；不改变 Everything 查询协议。

## 验证

- 前端模型：`node src/windows/search/model.test.mjs`、`fuzzyMatch.test.mjs`、`fileModel.test.mjs`、`historyModel.test.mjs`、`searchShortcuts.test.mjs`。
- 项目目录：`pnpm build`。
- `src-tauri/`：`cargo test --offline --lib -- --test-threads=1`、`cargo test --offline --test embedded_pages`、release 构建。
- 真实桌面目录只读验证确认桌面 `钉钉.lnk` 进入应用目录；隔离 WebView 联调通过拼音首字母、全拼前缀、错字与中文匹配和原有快捷键流程。
