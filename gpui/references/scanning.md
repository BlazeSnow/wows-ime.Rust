# GPUI 输入法扫描与合并（TSF/COM）

底层实现位于 `gpui/src/scanner.rs`（与 `src-tauri/src/scanner.rs` 业务一致），UI 调度与结果合并在 `gpui/src/app/input_method.rs`。仅 Windows 可用，不得引入跨平台扫描依赖。

## 1. COM 初始化与释放规则

1. `CoInitializeEx(None, COINIT_APARTMENTTHREADED)`：
   - `S_OK` 或 `S_FALSE`（`HRESULT(1)`）：本次调用负责结束时 `CoUninitialize()`；
   - `RPC_E_CHANGED_MODE`（`0x80010106`，有符号 `i32` 为 `-2147417850`）：线程已按其它套间模型初始化，**可继续用 COM，但绝不能 `CoUninitialize`**；
   - 其它失败 HRESULT：返回警告 `Tsf/CoInitializeFailed`（参数为格式化后的 16 位十六进制 HRESULT，如 `0x80010106` 风格固定宽度）。
2. `CoCreateInstance` 创建 `ITfInputProcessorProfiles`（CLSID `33C53A50-F456-4884-B049-85FD643ECFED`，`CLSCTX_INPROC_SERVER`）。失败返回 `Tsf/CreateProfilesObjectFailed`。
3. `GetLanguageList(&mut ptr, &mut count)` 取语言 ID 数组：
   - 失败返回 `Tsf/GetLanguageListFailed`；
   - `ptr` 为空返回 `Tsf/GetLanguageListEmpty`；
   - **非空指针必须用 `CoTaskMemFree` 释放**，`count == 0` 的判定放在释放**之后**执行，防止空列表分支漏释放。

COM 扫描调用必须在**同一个后台线程内**完成初始化到反初始化全过程（不要把 `ITfInputProcessorProfiles` 指针跨线程传）。

## 2. 枚举、过滤与分类推断

- 只处理以下语言 ID，其它语言一律跳过：

| 语言 ID | 含义 | 默认分类 |
| --- | --- | --- |
| `0x0804` | 简体中文（中国） | `ChineseSimplified` |
| `0x1004` | 简体中文（新加坡） | `ChineseSimplified` |
| `0x0404` | 繁体中文（台湾） | `ChineseTraditional` |
| `0x0C04` | 繁体中文（香港） | `ChineseTraditional` |
| `0x1404` | 繁体中文（澳门） | `ChineseTraditional` |
| `0x0411` | 日文 | `Japanese` |

- 对每个目标语言 `EnumLanguageProfiles` 迭代 `Next`：
  - `IsEnabledLanguageProfile` 为真才考虑；
  - `GetLanguageProfileDescription` 取描述并 `trim`，空串丢弃；
  - 噪音过滤（大小写不敏感）：名称包含 `输入体验` 或 `input experience` 时丢弃；
  - 分类推断：优先按 profile 的 `item.langid` 映射上表；映射不到时按名称关键词（全部转小写后包含匹配）：
    - `速成` / `倉頡` / `仓颉` / `注音` / `quick` / `cangjie` → 繁体；
    - `japanese` / `日文` → 日文；
    - `拼音` / `五笔` → 简体；
    - 都不匹配兜底 `ChineseSimplified`。
  - 候选项 `confidence` 固定为 `10`。
- 聚合用 `BTreeMap` 以 `display_name.to_lowercase()` 为键 `upsert`：同名已存在且 `existing.confidence >= new.confidence` 时保留旧的，否则覆盖；最终按 `display_name.to_lowercase()` 排序输出。

## 3. 警告码契约

| 警告码常量 | 字符串值 | 参数 |
| --- | --- | --- |
| `CO_INITIALIZE_FAILED_WARNING` | `Tsf/CoInitializeFailed` | HRESULT |
| `CREATE_PROFILES_OBJECT_FAILED_WARNING` | `Tsf/CreateProfilesObjectFailed` | HRESULT |
| `GET_LANGUAGE_LIST_FAILED_WARNING` | `Tsf/GetLanguageListFailed` | HRESULT |
| `GET_LANGUAGE_LIST_EMPTY_WARNING` | `Tsf/GetLanguageListEmpty` | 无 |
| `COM_EXCEPTION_WARNING` | `Tsf/ComException` | HRESULT |
| `GENERIC_EXCEPTION_WARNING` | `Tsf/GenericException` | 无 |

- 部分语言枚举失败时仍可保留已收集到的其它候选并返回 `Tsf/ComException` 警告。
- 警告码字符串与三语 locale JSON 中以 `Tsf/` 开头的键一一对应；`i18n::format_warning` 优先查本地化文案并填 `{0}`，查不到时回退原始警告码字符串。
- 调用外层在后台任务里包 `catch_unwind(scanner::scan)`，panic 兜底为 `Tsf/GenericException`。

## 4. UI 调度与合并策略（`input_method.rs`）

### 启动扫描（`silent = true`）

- `WowsApp::new` 先 `merge_saved_custom_ims()` 把 DB 中自定义输入法放进 `input_methods`（此时系统扫描还没回来，列表也不会完全空），再调 `start_scan(true)`。
- `start_scan` 若 `scan_in_flight` 已为 `true` 直接返回（防止并发重扫）；置 `true` 后在后台线程跑 `scanner::scan()`，回到主线程调 `apply_scan_result` 并把 `scan_in_flight` 置回 `false`。

### `apply_scan_result` 合并规则（修复后行为）

1. 取内存中现有自定义项 `customs`（保留其 `is_custom`、`category`、`is_selected`、`display_name`）。
2. 遍历本次扫描系统候选：
   - 若 `display_name` 大小写不敏感命中某个 `customs` 项 → **跳过该系统候选**（自定义项优先，避免同名两行共享 `SelectState` 和串勾选/删除）；
   - 若已在本次结果的 `seen_system` 键集合中 → 跳过（内部重名去重）；
   - 若旧内存中存在同小写名称的非自定义项 → **沿用旧项的 `category` 与 `is_selected`**；
   - 新出现的系统项 → 用候选默认分类、`is_selected = false`。
3. 把 `customs` 追加到扫描系统项之后，赋值给 `self.input_methods`；随后调 `merge_saved_custom_ims()`（幂等补充 DB 里的自定义项，同样做小写名称查重）和 `ensure_category_selects`。
4. `ensure_category_selects` 会清理已不存在名称的 `category_selects` 项；对**已存在的 `SelectState` 也调用 `set_selected_index` 同步模型分类**（避免重扫后下拉框显示旧分类而模型已重置的不一致）。`set_selected_index` 只改内部选中并 `notify`，不会触发 `SelectEvent::Confirm`。
5. `scan_outcome = Some((候选数量, 格式化后的警告或空串))`。

### 扫描结果提示与“下一步”

- `report_scan_outcome_now`：
  - `warning` 非空时一律弹 **Warning** toast：`count == 0` 用 `Status/ScanCompletedNoImeWithWarning`，`count > 0` 用 `Status/ScanCompletedWithCount` 换行拼接警告（即使扫描部分成功，用户也知道有语言枚举失败）；
  - `warning` 为空弹 Success `Status/ScanCompletedWithCount`。
- `report_scan_outcome` 用 `scan_notified` 去重；扫描未完成或尚无 `scan_outcome` 时不弹。
- 初始扫描静默（`silent = true`）且当前还在第 1 步时不自动弹扫描 toast；进入第 2 步时 `go_next` 调 `report_scan_outcome` 补报。
- `go_next` 第 1 步检查选中游戏路径非空（空则 `Status/GameRootInvalid`），若 `scan_in_flight` 为真则置 `advance_after_scan = true` 留在第 1 步；`apply_scan_result` 完成后发现 `advance_after_scan && step == 1`，清标志并推进 `step = 2` 同时触发通知与结果上报。第 2 步 `go_next` 始终校验 `selected_ime_count() > 0`（否则 `Status/SelectAtLeastOneIme`）。
