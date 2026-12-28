# 文件夹图标提取失败：原因与修复

日期：2026-12-25。版本保持1.2.1。

## 直接原因与复现

Windows的DirEntry::metadata和fs::metadata对普通NTFS目录返回不同的大小：目录枚举为0，句柄查询可能为4096或16384。原图标版本字符串包含目录大小，导致同一文件夹被错误判定为已变化，在调用Shell提取前返回Image source changed before extraction。

现场复现：documents的两种大小分别为0和16384；tsm更新、tuoray、tuoray (1)、workspace分别为0和4096。上述5个文件夹用生产枚举版本调用当前旧EXE均失败；不带版本检查时均可正常提取。K68_Isp_Bld_v300_App_v308的两种大小均为0，带版本检查仍能正常提取，与截图黄/白图标分布一致。

直接调用helper不启动桌面应用、托盘、配置或鼠标钩子。复现材料：.smoke-test/icon-extraction/baseline-results.json。

## 修复范围

- src-tauri/src/shell/enumerate.rs：共享版本生成函数，将目录大小归一化为0，保留创建/修改时间、文件大小和属性的版本检查。
- src-tauri/src/shell/image_proxy.rs：复用同一版本规则，元数据查询与DirEntry采用一致的不跟随链接语义。
- src-tauri/src/native/mod.rs：失败按1、2、4、8、16、32秒冷却后恢复重试；可视图标保留恢复定时器；成功清理该版本/尺寸的失败记录；失败计数饱和，日志按次数幂次记录具体错误。隐藏时不重新提交提取，显示后恢复。
- 保留两路helper并发、有界队列、raw/GPU预算和过期epoch/版本拒收；不修改图标占位外观、文件操作、排列规则、前端、依赖或版本号。

## 验证

- 新增生产单元测试在修复前复现目录大小4096与0不一致，修复后通过。
- 截图6个真实文件夹的生产helper测试在48/72px均通过，像素有效；伪造过期版本仍拒绝。命令为node scripts/test-folder-icon-versions.mjs，显式传EXE和目录；结果保存在.smoke-test/folder-icon-versions/results.json。
- node scripts/test-visibility-lifecycle.mjs：13项通过，包含两次失败后恢复、冷却定时器、成功清理、缓存淘汰后恢复、计数饱和、隐藏/显示和旧epoch隔离。新增回归在修复前复现4项失败。
- cargo test --offline --lib：303项通过、6项既有忽略、0失败。
- node scripts/test-clean-toggle.mjs：9项通过，双击恢复修复保持有效。
- Release构建通过；git diff --check通过。

更新后的启动和实际显示检查以原运行目录中的deployment-receipt.json为准。

## 2026-12-28 中断后续交付

- 已通过 Cindy 历史记录确认：上次已完成代码修复和构建，但未替换后台 EXE。
- 本次复验截图中的6个真实文件夹，48/72px图标均有有效像素，过期版本仍拒绝。
- 原运行目录dist-portable/s-Aura已替换为已验证的修复版，并重新启动；SHA256为E3ADFA2A5A44FE3A199A1943CDC777B813303CBE7133A7468BEC349920668DC7。
- 替换前后19个配置文件哈希一致；旧EXE和配置保存在dist-portable/upgrade-backup-folder-icons-20261228-095624。
- 启动日志确认两个原生栅栏窗口就绪，启动时无错误或警告。
- 交付记录：dist-portable/s-Aura/deployment-receipt.json。复验记录：.smoke-test/folder-icon-versions/results.json。
- 桌面当前被其他应用窗口遮挡，尚未目视核验栅栏图标；本次已验证图标提取、运行文件一致性、配置保留与启动。
