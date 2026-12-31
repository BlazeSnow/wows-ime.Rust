# GPUI 游戏配置写入规范（`ime_config.xml`）

本规则与 Tauri 版、原 WinUI 3 版严格一致，代码在 `gpui/src/gameconfig.rs` 与 `gpui/src/service.rs`。兼容性原则：**结构、分组顺序、Tag 与编码不允许漂移**。

## 1. 目标路径与目录选择

```text
<游戏根目录>\bin\<数字版本>\res_mods\ime_config.xml
```

- 扫描 `<游戏根目录>\bin\` 下的直接子目录，只保留**文件名非空且每个字符都是 ASCII 数字（`0-9`）**的目录（忽略 `patch`、英文目录等）。
- 目录按名称字符串序（小写后比较）排序处理；对每个目录产出 `res_mods\ime_config.xml` 目标路径。
- **写所有数字目录**：游戏或预下载可能对应任意一个版本目录，写全部可避免猜最大/第二大数字。不要硬编码任何具体版本号目录（`8842736` 等仅历史示例）。
- 游戏根目录为空白或 `bin` 下无数字目录时 `resolve_target_config_files` 返回空列表。

## 2. 游戏可执行文件校验

`gameconfig::has_game_executable(game_root)`：根目录存在 `WorldOfWarships.exe` 或 `Korabli.exe` 任一文件即真（用于国际服/国服/俄服不同客户端根目录识别）。

校验顺序（与 WinUI 3 一致）：

1. UI `prepare_write`（后台执行）先查 `has_game_executable` → 无则 `Status/GameExeNotFound`；再解析数字版本目录 → 空则 `Status/BinVersionDirectoryNotFound`；有目标后统计已存在 `ime_config.xml` 数量决定弹覆盖还是新增确认。
2. `service::write_config_files(game_root, definitions)`（后台写盘入口）：
   - `definitions` 为空 → `AppError` code `ErrorNoInputMethodSelected`（无 detail）；
   - 数字目录解析为空 → code `ErrorBinVersionDirectoryNotFound`（无 detail）；
   - 调 `gameconfig::write_config_files` 写盘，失败映射为 `ErrorWriteConfigFailed` + `detail`（出错目标路径与 OS 错误信息）；成功返回写入的文件数 `targets.len()`。

UI 错误展示 `describe_app_error`（`app.rs`）把稳定错误码映射为可读本地化文本：

- `ErrorNoInputMethodSelected` → `Status/SelectAtLeastOneIme`；
- `ErrorBinVersionDirectoryNotFound` → `Status/BinVersionDirectoryNotFound`；
- `ErrorWriteConfigFailed` → 有非空 detail 返回 detail（外层包一次 `Status/WriteFailed`），无 detail 返回 `Status/WriteTargetNotWritable`；
- 其它 code 回退 `detail` 或 `code`。

## 3. XML 文档结构

```xml
<data>
  <language>
    <ChineseSimplified>
      <imeName>微软拼音</imeName>
      <displayName>微软拼音</displayName>
      <Tag>GFxIME_Ch_Simp</Tag>
    </ChineseSimplified>
    <Japanese />
    <ChineseTraditional />
  </language>
</data>
```

硬性规则：

- 根节点 `<data>` → `<language>`，分组顺序固定 **`ChineseSimplified` → `Japanese` → `ChineseTraditional`**。
- 每个输入法依次写 `<imeName>`、`<displayName>`、`<Tag>` 三行，`imeName` 与 `displayName` 文本相同（写入选中的 `InputMethodDefinition.display_name`）。
- 空分组写自闭合 `<Japanese />`（尖括号后带空格再 `/>`，与原版 `XDocument` 输出一致）。
- 末尾换行：文档以 `  </language>\n</data>\n` 结尾，无 XML 声明。
- 缩进：2 空格一级（`<data>` 0、`<language>` 2、分组 4、内部字段 6 空格）。

### 分类与 Tag 映射

| `ImeCategory` | 分组标签 | `<Tag>` 值 |
| --- | --- | --- |
| `ChineseSimplified` | `ChineseSimplified` | `GFxIME_Ch_Simp` |
| `ChineseTraditional` | `ChineseTraditional` | `GFxIME_Ch_Trad_Array` |
| `Japanese` | `Japanese` | `GFxIME_Jp` |

## 4. 转义、字符过滤与编码

- XML 特殊字符转义：`&` → `&amp;`、`<` → `&lt;`、`>` → `&gt;`、`"` → `&quot;`、`'` → `&apos;`（注意 `&` 先转义）。
- 非法 XML 1.0 字符（除 `\t` / `\n` / `\r` 以外的控制字符，以及 `U+FFFE` / `U+FFFF`）**直接过滤丢弃**，避免生成非法 XML。
- 编码：**UTF-8 无 BOM**（`document.as_bytes()`，不加 `\u{FEFF}`）。带 BOM 时部分解析器把根元素读成 `\ufeffdata` 导致游戏读不到配置。
- 写盘：对每个目标路径先 `fs::create_dir_all(parent)`（自动创建 `res_mods`），再 `fs::write` 覆盖写入。任一文件失败立即停止并返回带具体路径的 `WriteFailure`。

## 5. 为什么不引入 XML 序列化库

文档生成只有固定骨架与 3 个字段，`gameconfig.rs` 手写字符串拼接 + 转义即可：

- 保证与 WinUI 3 的 `XDocument` 输出逐字节对齐（`XDocument` 默认 2 空格缩进、`<Japanese />` 带空格、无声明）；
- 避免 `quick-xml` 的 `<Japanese/>`（无空格）等序列化细节差异与版本变动风险；
- 非法控制字符过滤仍需自己写。单测已覆盖分组顺序、Tag、转义、控制字符过滤、无 BOM 写入与全部目标目录覆盖。

## 6. 游戏更新与重新写入

- 游戏大版本更新会新增 `bin\<新数字>` 目录，旧目录里的 XML 不会自动进入新目录；ModStation / Aslain / Steam 校验完整性也可能清理或覆盖 `res_mods`。
- 所以工具在写入成功的 toast（`Status/WriteSucceededWithCount`）里明确提示「游戏更新后需重新写入配置」。游戏更新后用户只需重新运行本工具点一次写入。
- 只要 `<游戏根目录>\bin` 下有纯数字目录且客户端仍走 TSF/`GFxIME` 配置机制，本机制无需跟着游戏版本号改代码。
