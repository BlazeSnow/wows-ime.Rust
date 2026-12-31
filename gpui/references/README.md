# GPUI 参考文档索引

本目录只描述 **`gpui/` GPUI 原生版**的实现、规范与决策，由 [../DEVELOPMENT.md](../DEVELOPMENT.md) 统一索引。

## 与根目录 `references/` 的关系

根目录 `references/` 是原 Tauri 2（Rust 后端 + React/shadcn 前端）重构版文档。GPUI 版有两类内容：

1. **业务规则不变、直接继承**：`ime_config.xml` 的文件位置/结构/编码规则、TSF 扫描目标语言与警告码、SQLite 表结构与 WinUI 3 旧数据迁移映射，与 Tauri 后端保持一致（对应根 `game-config.md` / `scanning.md` / `storage.md` 的业务部分）。
2. **GPUI 独有、以本目录为准**：
   - UI 组件与交互（`gpui-kit`、GPU 线程与后台 executor、原生弹窗、窗口标题栏与 Sidebar）；
   - 持久化的**增量事务写入与失败回滚语义**（GPUI 不再用 UI 全量快照覆盖自定义表）；
   - 数据目录实测行为与**跨 Tauri/GPUI 共享单实例互斥量**；
   - `auto` 语言探测（Win32 `GetUserPreferredUILanguages` 而非浏览器 `navigator.languages`）；
   - **独立版本号**（`gpui/Cargo.toml`）、独立 tag 前缀 `gpui-v*`、GitHub prerelease CI 与手动上传商店包 flight 流程。

## 文件列表

- [architecture.md](architecture.md) — 代码结构、启动顺序、状态模型、异步任务与线程安全
- [features.md](features.md) — 产品功能、用户流程、边界与验收要点
- [ui.md](ui.md) — GPUI 视图树、`Sidebar`、三步向导、弹窗、事件冒泡、主题与无障碍
- [game-config.md](game-config.md) — `ime_config.xml` 生成与写入规范
- [scanning.md](scanning.md) — TSF/COM 输入法扫描与结果合并规范
- [storage.md](storage.md) — SQLite 持久化、增量事务、失败处理、单实例与旧版迁移
- [i18n.md](i18n.md) — 多语言资源、语言模式与 `auto` 规则
- [release.md](release.md) — 版本、本地 MSIX 打包、CI 与商店测试 flight 手动上传
- [testing.md](testing.md) — 测试基线、GPUI 无头测试方法与常见坑
