# GPUI 功能规格

GPUI 版与 Tauri 版产品定位一致：扫描系统已启用的中文/日文输入法，把用户勾选的部分写入游戏 `ime_config.xml`，让游戏内输入时能切到这些输入法。不修改游戏其它文件，不做 DLL 注入。

## 1. 用户流程（三步向导）

### 第 1 步 · 游戏根目录

- 五个预设路径（固定列表）：Steam（国际服）、Wargaming.net（国际服）、Epic Games（国际服）、Lesta（俄服）、360（国服）。
- 添加自定义路径：
  - 先检查原生窗口句柄，拿不到则弹 `Status/WindowHandleUnavailable` 错误 toast，不打开无属主对话框；
  - 用 `rfd::FileDialog` + `.set_parent(window)` 弹系统目录选择器（主窗口为属主，Alt+Tab 后不会藏在主窗口后造成假死）；
  - 路径与列表中已有项（含预设）按大小写不敏感比较：已存在则切换选中并弹 `Status/CustomGamePathExists` 信息提示；不存在则弹成功提示 `Status/CustomGamePathAdded` 并设为当前选中。
- 每行整行点击选中；单选圈单独拦截冒泡避免二次处理；自定义路径行右侧“删除”按钮**必须拦截冒泡**，点击弹确认框且不改变当前选中路径。
- 删除自定义路径：确认前二次弹窗，确认删除当前选中路径时选中项回退到剩余列表首项（预设第一项），DB 中 `Game.SelectedPath` 同步更新；删除失败内存与选中项均不变。
- “打开目录”按钮：后台线程调用 `open::that_detached` 打开当前 `selected_game_path`，失败弹 `Status/OpenDirectoryFailed`（带路径）。
- 持久化：选中路径和自定义路径写 `settings.db`，下次启动恢复（默认选中值缺失时回退第一个预设路径）。

### 第 2 步 · 输入法选择

- 进入前处理扫描时序：
  - 启动时已同步从 DB 载入自定义输入法，系统项由后台 TSF 扫描补入；
  - 第 1 步点“下一步”若 `scan_in_flight` 为真，不立刻带空列表进第 2 步，而是记录 `advance_after_scan = true`，等扫描结果应用后自动进入第 2 步并按规则上报扫描结果；
  - 扫描结果与系统项/自定义项合并时：**保留已有系统项的勾选和分类**（按名称大小写不敏感匹配），新系统项默认不勾选并使用扫描默认分类；同名自定义项优先保留，同名系统候选跳过，杜绝两行同名；同名内部也按扫描结果去重。
- 每行显示：勾选框、名称、来源标签（非自定义显示“系统”标签 `Ime/SystemSource`）、分类下拉框（中文简体 / 中文繁体 / 日文）、自定义项右侧删除按钮。支持表头全选/半选状态。
- 分类修改：
  - 系统输入法分类只改当前会话内存（不写自定义表）；
  - 自定义输入法分类先 upsert 该条到 DB 成功后再改内存；写库失败弹 `Status/SaveFailed`，内存不变并把下拉框 `SelectState` 回滚到模型原分类。
- 添加自定义输入法（按钮或弹窗内按 Enter）：
  - 名称 `trim` 后为空：警告 `Status/ImeNameEmpty`，**弹窗保持打开**；
  - 名称与现有任意项大小写不敏感重名：警告 `Status/ImeNameExists`，弹窗保持打开并保留输入；
  - 写库失败：错误 toast `Status/SaveFailed`，弹窗保持打开；
  - 成功：追加为已勾选的自定义项、创建/同步分类 `SelectState`、落库后弹 `Status/CustomImeAdded`，关闭弹窗。
- 删除自定义输入法：确认弹窗确认后从 DB 删除该行，再移除内存中 `is_custom` 匹配项与对应 `category_selects`（不误删同名系统项），弹 `Status/CustomImeDeleted`；失败保持弹窗打开且内存不变。
- “重新扫描”：扫描期间按钮禁用；完成后保留勾选和分类（见上），并在 `scan_outcome` 有警告时一律弹 Warning toast（`count == 0` 用 `Status/ScanCompletedNoImeWithWarning`，`count > 0` 用完成数量文案换行拼接警告内容），无警告弹成功数量 toast。

### 第 3 步 · 确认写入

- 进入第 2 步→第 3 步的前置：至少勾选 1 个输入法（`Status/SelectAtLeastOneIme`）。
- 汇总展示当前游戏根目录与已选输入法（序号、名称、分类标签）；长名称/长路径有省略号截断。
- 点击“写入配置”（`prepare_write`）：
  - `prepare_in_flight` 或 `write_in_flight` 时忽略重复触发；按钮在两者进行中均禁用；
  - 先同步检查勾选数与路径非空，再后台执行：游戏 exe 存在性（不存在弹 `Status/GameExeNotFound`）→ `bin` 数字版本目录解析（为空弹 `Status/BinVersionDirectoryNotFound`）→ 已存在目标 XML 计数；
  - 后台完成回主线程后复位 `prepare_in_flight`，根据计数弹「覆盖」（`Dialog/Overwrite/*`，带已有文件数）或「新增」（`Dialog/AddConfig/*`，带目标目录数）确认弹窗。
- 确认写入（弹窗确定按钮或 Enter）：
  - 调 `confirm_write` 返回 `bool`：若 `write_in_flight` 或前置校验失败返回 `false`（弹窗不关）；成功启动后台写入返回 `true`（弹窗关闭）。
  - 后台调用 `service::write_config_files` 写所有数字版本目录；完成后回主线程复位 `write_in_flight`：
    - 成功：弹 `Status/WriteSucceededWithCount`（实际更新文件数），并写一次 `Game.SelectedPath`；
    - 失败：弹 `Status/WriteFailed`（内容经 `describe_app_error` 本地化映射）。
  - 自定义输入法已在增删改时按项落库，写入成功分支**不再做全量快照重写**。

## 2. 设置页

- 语言下拉：自动 / 简体中文 / 繁體中文 / 日本語，切换立即生效（详见 [i18n.md](i18n.md) 与 [ui.md](ui.md)）；语言偏好写库失败时弹 `Status/SaveFailed` 错误 toast，但当前会话语言仍切换。
- 软件官网（`https://wows.blazesnow.com/`）与软件仓库（`https://github.com/BlazeSnow/wows-ime.Rust`）卡片及打开按钮：调用 `open::that_detached` 打开，失败弹 `Status/OpenProjectWebsiteFailed` / `Status/OpenProjectRepositoryFailed`。
- 软件版本卡片：显示 `env!("CARGO_PKG_VERSION")`（来自 `gpui/Cargo.toml` 的三段版本，与四段 MSIX 包版本相差末尾 `.0`）。

## 3. 约束与明确不做

- 游戏根目录必须有 `WorldOfWarships.exe`（国际服/国服）或 `Korabli.exe`（俄服 Lesta）才会通过写入前检查；`service::write_config_files` 本身校验输入法非空与数字版本目录非空（错误码与 Tauri 一致）。
- 目标位置只由 `<游戏根目录>\bin\` 下**名称全为 ASCII 数字的目录**决定，写所有命中的目录（同时覆盖当前版本和预下载目录，无需判断最大或第二大数字）。
- 不做：自动下载/安装游戏、多实例游戏同时管理、DLL 注入、修改游戏 exe 或其它配置文件、直接上传微软商店（CI 只发 GitHub prerelease）。
- 正式分发渠道是微软商店 MSIX；便携单文件 exe 仅作本地测试（见 [release.md](release.md)）。
