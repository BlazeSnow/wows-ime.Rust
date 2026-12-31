# GPUI 持久化、单实例与数据迁移

代码位于 `gpui/src/storage.rs`（表结构、迁移与基础读写）、`gpui/src/service.rs`（初始化与偏好服务）和 `gpui/src/single_instance.rs`。

## 1. 数据库位置与共享边界

- 数据目录 `service::default_data_dir()`：
  1. 环境变量 `APPDATA` 非空时取 `%APPDATA%\com.blazesnow.wowsime`；
  2. 否则 `USERPROFILE` 非空时取 `%USERPROFILE%\AppData\Roaming\com.blazesnow.wowsime`；
  3. 两者都缺失的极端环境兜底 `std::env::temp_dir()\com.blazesnow.wowsime`（正常 Windows 会话不触发）。
- 数据库文件：`<数据目录>\settings.db`。
- **共享行为实测**：包身份 `BlazeSnow.WOWS-IME`、fullTrust 应用在本机实测 MSIX 容器内 `APPDATA` 环境变量未重定向到包私有 `LocalCache`，因此商店 Tauri MSIX、GPUI MSIX 与未打包便携 exe 在本机都读写**同一个真实 `%APPDATA%\com.blazesnow.wowsime\settings.db`**。不同 Windows 构建若对包进程重定向 `APPDATA`，则以系统实际行为为准——代码固定读环境变量，所以跟随系统解析结果。
- `service::open_app_state()` 初始化顺序：
  1. `create_dir_all(data_dir)`；
  2. `storage::open(db_path)`（`Connection::open` + 显式 `busy_timeout(5s)` + `initialize` 建表与修表）；
  3. 查找旧 WinUI 3 包 LocalState 目录并调用 `migrate_legacy_data`（错误忽略，不阻断启动）；
  4. 写 `Settings.SchemaVersion = "1"`（错误忽略）。

## 2. 表结构（与原 WinUI 3 版一致）

### `settings`（KV 表）

| 键常量 / 值 | 说明 |
| --- | --- |
| `SETTING_LANGUAGE` = `Settings.Language` | `auto` / `zh-Hans` / `zh-Hant` / `ja`（读库非法值回退 `auto`；写库前 `language::normalize_mode`） |
| `SETTING_SELECTED_GAME_PATH` = `Game.SelectedPath` | 当前选中的游戏根目录 |
| `SETTING_SCHEMA_VERSION` = `Settings.SchemaVersion` | 当前为 `1` |
| `SETTING_LEGACY_MIGRATED` = `Settings.LegacyMigrated` | 旧版数据迁移完成标记（存 DB，不依赖文件改名成功） |

### `custom_game_paths`

- 列：`display_name TEXT NOT NULL`、`path TEXT PRIMARY KEY`、`created_at` / `updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP`。
- 读取排序：`ORDER BY updated_at, path`。

### `custom_input_methods`

- 列：`display_name TEXT PRIMARY KEY`、`category TEXT NOT NULL`、`created_at` / `updated_at` 同上。
- `category` 存 `ImeCategory::as_str()`（`ChineseSimplified` / `ChineseTraditional` / `Japanese`），读回时 `ImeCategory::from_stored`（未知值回退简体）。
- 读取排序：`ORDER BY updated_at, display_name`。

### 修表兼容（`ensure_timestamp_defaults`）

早期版本 `created_at` / `updated_at` 声明了 `NOT NULL` 却没 `DEFAULT`，导致部分列 INSERT 报 `NOT NULL constraint failed`。启动建表后检查建表 SQL 是否有 `DEFAULT`；缺失则重建新表（带默认时间戳）→ 拷贝全部原行（含时间戳）→ 删旧表改名，**保留用户数据**。

## 3. 增量写入语义（GPUI 与 Tauri UI 的重要差异）

`storage::save_custom_game_paths` / `save_custom_input_methods` 这种“upsert 全列表 + `delete_missing_rows` 删除缺失行”的全量同步，在 GPUI 中**只保留给旧版数据迁移与单元测试**，普通 UI 保存**不再调用**（避免多进程/旧内存快照把对方刚加的行删掉或复活）。

UI 用的是以下按主键增量函数（`storage.rs`）：

- 游戏路径：
  - `upsert_custom_game_path`（单条 upsert）；
  - `delete_custom_game_path`（按 `path` 主键删除）；
  - `upsert_custom_game_path_and_select`：**单事务**内 upsert 自定义路径并写 `Game.SelectedPath`（`unchecked_transaction` 包住全部写操作后 commit，中途出错整体回滚）；
  - `delete_custom_game_path_and_fix_selection`：**单事务**内删除路径行，并执行 `UPDATE settings SET value = fallback WHERE key = 'Game.SelectedPath' AND value = 被删路径`（只有 DB 当前选中值恰好是被删路径时才改为回退值，不覆盖其它外部并发写入）。
- 自定义输入法：
  - `upsert_custom_input_method`（单条 upsert）；
  - `delete_custom_input_method`（按 `display_name` 删除指定行，不会误删不在删除调用内的行）。

### UI 层调用铁律（`game_path.rs` / `input_method.rs`）

1. **先写库成功，再改内存与弹成功 toast**。写库失败只弹 Error 级 `Status/SaveFailed`（内容带错误文本），返回 `false` 给调用方（例如弹窗提交闭包因此保持弹窗打开），内存完全不变。
2. 互斥锁中毒（`state.db.lock()` 失败）统一用 `storage::lock_poisoned_error()`（`rusqlite::Error::InvalidPath("db lock poisoned")`），不要把裸 `"lock"` 字符串拼给用户。
3. 各操作细节：
   - `select_game_path`：选中路径有变化时先 `service::save_selected_game_path` 成功后再赋给 `self.selected_game_path`，返回 `bool`。
   - `add_custom_game_path_at`（纯路径参数、不弹对话框，方便测试）：已有路径走 `select_game_path`，只有选中写库成功才弹 `CustomGamePathExists`；新路径先跑 `upsert_custom_game_path_and_select`，成功后 push 内存、改 `selected_game_path`、弹 `CustomGamePathAdded`。
   - `confirm_delete_game_path`：先在内存算出回退首项路径，调 `delete_custom_game_path_and_fix_selection` 事务成功后，再移除内存行并在 `was_selected` 时更新本地选中路径、弹 `CustomGamePathDeleted`。不在事务外再单独写一次选中路径（保持原子性）。
   - `change_category`：系统输入法只改内存（不落自定义表）；自定义输入法先 `upsert_custom_input_method`，失败时弹 SaveFailed 并调 `ensure_category_selects` 把 `SelectState` 显示回滚到模型原分类。
   - `add_custom_ime` / `confirm_delete_ime`：先 `upsert_custom_input_method` / `delete_custom_input_method` 成功后再改 `input_methods` 与 `category_selects`。`confirm_delete_ime` 只在列表存在匹配 `is_custom` 项时执行，移除内存时也只删 `item.is_custom` 项。
   - 写配置成功分支不再调用自定义表全量保存（自定义项已即时按项持久化）。
4. 简单设置 upsert（`set_setting`）与偏好读取：写偏好走 `service::set_language_preference` 返回 `rusqlite::Result<()>`，UI 失败弹 SaveFailed 但允许会话内切换；读设置/读列表遇到 DB 异常回退默认值或空列表，避免 UI 崩溃。

## 4. 单实例互斥（`single_instance.rs`）

- 互斥量名称：`com.blazesnow.wowsime-sim` —— **与 Tauri `tauri-plugin-single-instance` 在 Windows 的命名规则 `<identifier>-sim` 完全相同**。效果：
  - 双开 GPUI 会识别已有实例并退出；
  - Tauri 版正在运行时启动 GPUI（或反过来）也不会并存写同一个 `settings.db`（Tauri 二次启动找不到它预期的辅助窗口时只记 warn 后 `exit(0)`，行为安全）。
- Win32 实现细节：
  - `CreateMutexW(None, true, PCWSTR(...))` 成功后**立即读取 `GetLastError()`**；
  - 若 `ERROR_ALREADY_EXISTS`：只 `CloseHandle` 本次新句柄并返回 `SingleInstance::AlreadyRunning`，**绝不调用 `ReleaseMutex`**（它不是本句柄新获得的持有，乱 Release 会释放别人或干扰计数）；
  - 首次创建返回 `SingleInstanceGuard`，Drop 时依次 `ReleaseMutex` 再 `CloseHandle`。guard 在 `main` 中活到 GPUI `.run()` 结束。
- 已有实例时激活窗口：`FindWindowW` 按三语 `AppDisplayName` 标题找窗口，检查 `IsWindowVisible` 且窗口所属 PID 不是本进程（`GetWindowThreadProcessId`），然后 `ShowWindow(SW_RESTORE)` + `SetForegroundWindow`；找不到则弹原生信息框后退出码 `0`。

## 5. 旧 WinUI 3 数据迁移（只读来源、只增不删）

来源目录：`%LOCALAPPDATA%\Packages\BlazeSnow.WOWS-IME_*\LocalState\`。包族目录有发布者哈希后缀，**按 `BlazeSnow.WOWS-IME` 前缀在 `Packages` 下查找**，不要写死后缀。

按“先新后旧”读取：

| 旧版 | 位置 | 内容 |
| --- | --- | --- |
| v2026.6.5 起 | `LocalState\settings.db` | `custom_game_paths`、`custom_input_methods` 两张表（结构相同，行级拷贝并保留 `created_at`/`updated_at`） |
| 更早版本 | `LocalState\config.json` | `SelectedGamePath`（或 `GameDir`）、`GamePaths[]`（`Path`/`Name`）、`Ime[]`（`Name`/`Category`） |

迁移规则：

- 两来源都有时以 `settings.db` 为准（更完整的新格式）；
- `settings.db` 来源的标量限制：旧版 SQLite 里没有 `settings` 表（旧版标量 LocalSettings 存在注册表/`settings.dat` 而非库内），按约定**不迁移标量设置**——语言偏好回退默认 `auto` 跟随系统，选中路径沿用当前库已有值或回退到自定义/预设首项；
- `config.json` 来源额外迁移选中路径：取 `SelectedGamePath`（trim 后非空，否则回退 `GameDir` trim 后非空）写入 `Game.SelectedPath`（upsert），连同 `GamePaths` 与 `Ime[]` 一起迁移；
- `GamePaths[].Name` 为空时用目录名、再为空用完整路径；`Ime[]` 无名称或空白跳过，未知 `Category` 归为 `ChineseSimplified`；
- **迁移写入只 upsert、绝不删除已有行**（防止把新版用户已添加的数据删掉），按主键 upsert 保留已有新增项；
- 迁移成功后 `config.json` 改名为 `config.json.migrated`（已存在先删），同时在库中写 `Settings.LegacyMigrated` 标记；改名失败有标记也不会重复迁移；
- 数据落库失败时不写标记、不改名，下次启动重试；`open_app_state` 对迁移错误容错忽略，保证应用能启动。

## 6. 相关测试

- `src/storage/tests.rs`：建表幂等、时间戳缺省重建保留数据、列表读写与排序、旧 `settings.db` / `config.json` 迁移、只运行一次、改名失败幂等、未知分类回退、保留新版已有数据等。
- `src/app/tests.rs`：用 `DROP TABLE` 或 SQLite `RAISE(ABORT)` 触发器模拟 upsert/delete 失败，验证 UI 内存不变、事务整体回滚（无半写状态）、下拉框回滚、系统分类不受 DB 失败影响；用第二个 SQLite 连接写入“外部行”验证增量保存不会删外部行；语言偏好写库失败会话内仍切换。
