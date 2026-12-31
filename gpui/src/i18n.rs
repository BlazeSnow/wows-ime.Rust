//! 多语言支持：直接复用原仓库 `src/locales/*.json` 三份资源（扁平键、`{0}` 占位符）。
//!
//! 与前端 i18next 的行为对齐：
//! - 键名不做分隔符解析（含 `.` 与 `/`）；
//! - 当前语言查不到时回退简体中文，再回退原始键名（warning 格式化据此判断回退）；
//! - `auto` 语言偏好按 Windows 用户首选 UI 语言列表（`GetUserPreferredUILanguages`）依次匹配推断，规则与前端 `src/i18n.ts` 一致。

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use crate::language;

const ZH_HANS: &str = include_str!("../locales/zh-Hans.json");
const ZH_HANT: &str = include_str!("../locales/zh-Hant.json");
const JA: &str = include_str!("../locales/ja.json");

static TABLES: OnceLock<HashMap<&'static str, HashMap<String, String>>> = OnceLock::new();
static CURRENT: RwLock<&'static str> = RwLock::new(language::CHINESE_SIMPLIFIED);

#[cfg(test)]
pub(crate) static TEST_LANG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn tables() -> &'static HashMap<&'static str, HashMap<String, String>> {
    TABLES.get_or_init(|| {
        let mut map = HashMap::new();
        for (code, raw) in [
            (language::CHINESE_SIMPLIFIED, ZH_HANS),
            (language::CHINESE_TRADITIONAL, ZH_HANT),
            (language::JAPANESE, JA),
        ] {
            let parsed: HashMap<String, String> =
                serde_json::from_str(raw).expect("locale JSON must be valid");
            map.insert(code, parsed);
        }
        map
    })
}

/// 当前生效语言（`zh-Hans` / `zh-Hant` / `ja`）。
pub fn current_language() -> &'static str {
    *CURRENT.read().expect("i18n lock poisoned")
}

/// 按语言偏好（`auto` 或三种显式语言）解析生效语言并切换。
pub fn apply_preference(preference: &str) -> &'static str {
    let mode = language::normalize_mode(preference);
    let resolved = if mode == language::AUTOMATIC {
        resolve_system_language()
    } else {
        mode
    };
    *CURRENT.write().expect("i18n lock poisoned") = resolved;
    gpui_kit::component::set_locale(match resolved {
        language::CHINESE_TRADITIONAL => "zh-TW",
        language::JAPANESE => "ja",
        _ => "zh-CN",
    });
    resolved
}

/// 读取系统首选 UI 语言列表，按列表顺序匹配首个支持的语言；规则与前端 `resolveSystemLanguage` 一致。
pub fn resolve_system_language() -> &'static str {
    let raw = user_preferred_ui_languages_raw();
    let labels = parse_multi_sz(&raw);
    match_supported_language(&labels).unwrap_or(language::CHINESE_SIMPLIFIED)
}

/// 两段式读取 `GetUserPreferredUILanguages(MUI_LANGUAGE_NAME)` 的多字符串缓冲。
fn user_preferred_ui_languages_raw() -> Vec<u16> {
    use windows::core::PWSTR;
    use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};

    unsafe {
        let mut num_langs = 0u32;
        let mut char_len = 0u32;
        // 首次传空缓冲通常返回错误并回填所需字符数（含终止 NUL），属正常流程
        let _ = GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut num_langs,
            None,
            &mut char_len,
        );
        if char_len == 0 {
            return Vec::new();
        }
        let mut buf = vec![0u16; char_len as usize];
        if GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut num_langs,
            Some(PWSTR(buf.as_mut_ptr())),
            &mut char_len,
        )
        .is_ok()
        {
            buf.truncate(char_len as usize);
            return buf;
        }

        // 二次调用失败（例如缓冲在调用间又变化）时按更新后长度再扩一次重试
        let retry_len = (char_len as usize).max(buf.len() + 32);
        let mut retry = vec![0u16; retry_len];
        let mut retry_chars = retry.len() as u32;
        if GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut num_langs,
            Some(PWSTR(retry.as_mut_ptr())),
            &mut retry_chars,
        )
        .is_ok()
        {
            retry.truncate(retry_chars as usize);
            retry
        } else {
            Vec::new()
        }
    }
}

/// 解析 Windows 多字符串（NUL 分隔、双 NUL 结束）；双 NUL 之后的垃圾忽略，末尾单 NUL 或缺 NUL 也兼容。
pub(crate) fn parse_multi_sz(buf: &[u16]) -> Vec<String> {
    let mut labels = Vec::new();
    let mut current = Vec::new();
    for &unit in buf {
        if unit == 0 {
            if current.is_empty() {
                break;
            }
            labels.push(String::from_utf16_lossy(&current));
            current.clear();
        } else {
            current.push(unit);
        }
    }
    if !current.is_empty() {
        labels.push(String::from_utf16_lossy(&current));
    }
    labels
}

/// 依次遍历语言标签，第一个命中支持规则的标签决定结果；不匹配的标签跳过继续往后看。
pub(crate) fn match_supported_language<S: AsRef<str>>(languages: &[S]) -> Option<&'static str> {
    for raw in languages {
        let lower = raw.as_ref().to_lowercase();
        if lower.starts_with("zh-hant")
            || lower.starts_with("zh-tw")
            || lower.starts_with("zh-hk")
            || lower.starts_with("zh-mo")
        {
            return Some(language::CHINESE_TRADITIONAL);
        }
        if lower.starts_with("zh-hans")
            || lower.starts_with("zh-cn")
            || lower.starts_with("zh-sg")
        {
            return Some(language::CHINESE_SIMPLIFIED);
        }
        if lower.starts_with("ja") {
            return Some(language::JAPANESE);
        }
    }
    None
}

fn lookup<'a>(table: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    table.get(key).map(String::as_str)
}

fn lookup_raw(key: &str) -> Option<&'static str> {
    let tables = tables();
    let current = current_language();
    tables
        .get(current)
        .and_then(|t| lookup(t, key))
        .or_else(|| {
            tables
                .get(language::CHINESE_SIMPLIFIED)
                .and_then(|t| lookup(t, key))
        })
}

fn substitute(template: &str, args: &[String]) -> String {
    let mut out = template.to_string();
    for (index, value) in args.iter().enumerate().rev() {
        out = out.replace(&format!("{{{index}}}"), value);
    }
    out
}

/// 翻译文案，未命中返回键名本身（与 i18next 一致）。
pub fn t(key: &str) -> String {
    lookup_raw(key).unwrap_or(key).to_string()
}

/// 翻译带 `{0}` 占位符的文案。
pub fn t_args(key: &str, args: &[String]) -> String {
    substitute(&t(key), args)
}

/// 返回某键在全部三语中的翻译（去重），不依赖当前语言；供跨实例按标题查找窗口等场景使用。
pub fn all_translations(key: &str) -> Vec<String> {
    let tables = tables();
    let mut out: Vec<String> = Vec::new();
    for code in [
        language::CHINESE_SIMPLIFIED,
        language::CHINESE_TRADITIONAL,
        language::JAPANESE,
    ] {
        if let Some(value) = tables.get(code).and_then(|t| lookup(t, key)) {
            if !out.iter().any(|existing| existing == value) {
                out.push(value.to_string());
            }
        }
    }
    out
}

/// 扫描警告码格式化：本地化键存在时返回翻译，否则回退原始警告码（与前端 `formatWarning` 一致）。
pub fn format_warning(code: &str, args: &[String]) -> String {
    let tables = tables();
    let current = current_language();
    let found = tables
        .get(current)
        .and_then(|t| lookup(t, code))
        .or_else(|| {
            tables
                .get(language::CHINESE_SIMPLIFIED)
                .and_then(|t| lookup(t, code))
        });
    match found {
        Some(template) => substitute(template, args),
        None => code.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::TEST_LANG_LOCK as LANG_LOCK;
    use super::*;

    #[test]
    fn three_locales_load_and_have_all_104_keys() {
        let tables = tables();
        for code in ["zh-Hans", "zh-Hant", "ja"] {
            assert_eq!(tables[code].len(), 104, "{code} key count");
            assert!(tables[code].contains_key("Step/GamePath"));
            assert!(tables[code].contains_key("Step/InputMethod"));
            assert!(tables[code].contains_key("Step/ConfirmWrite"));
            assert!(tables[code].contains_key("Status/InstanceAlreadyRunning"));
            assert!(tables[code].contains_key("Dialog/StartupError/Title"));
            assert!(tables[code].contains_key("Status/DbInitFailed"));
            assert!(tables[code].contains_key("Status/WindowOpenFailed"));
            assert!(tables[code].contains_key("Status/WriteTargetNotWritable"));
        }
        assert_eq!(all_translations("AppDisplayName").len(), 3);
        assert_eq!(
            all_translations("Status/InstanceAlreadyRunning").len(),
            3
        );
    }

    #[test]
    fn gpui_locales_match_root_locales_exactly() {
        assert_eq!(
            include_str!("../locales/zh-Hans.json"),
            include_str!("../../src/locales/zh-Hans.json")
        );
        assert_eq!(
            include_str!("../locales/zh-Hant.json"),
            include_str!("../../src/locales/zh-Hant.json")
        );
        assert_eq!(
            include_str!("../locales/ja.json"),
            include_str!("../../src/locales/ja.json")
        );
    }

    #[test]
    fn placeholder_substitution_handles_multiple_args() {
        assert_eq!(
            substitute(
                "确定要删除“{0}”吗？\n{1}",
                &["路径A".into(), "C:\\A".into()]
            ),
            "确定要删除“路径A”吗？\nC:\\A"
        );
    }

    #[test]
    fn apply_preference_switches_language_immediately() {
        let _guard = LANG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        apply_preference("zh-Hant");
        assert_eq!(t("Nav/Home"), "主頁");
        apply_preference("ja");
        assert_eq!(t("Nav/Home"), "ホーム");
        apply_preference("zh-Hans");
        assert_eq!(t("Nav/Home"), "主页");
        apply_preference("auto");
    }

    #[test]
    fn preferred_language_list_matching_follows_first_supported_order() {
        assert_eq!(
            match_supported_language(&["en-US", "zh-TW", "zh-CN"]),
            Some("zh-Hant")
        );
        assert_eq!(
            match_supported_language(&["zh-CN", "zh-TW"]),
            Some("zh-Hans")
        );
        assert_eq!(match_supported_language(&["ja-JP", "en-US"]), Some("ja"));
        assert_eq!(match_supported_language(&["en-US", "ja"]), Some("ja"));
        assert_eq!(match_supported_language(&["zh-HK", "zh-CN"]), Some("zh-Hant"));
        assert_eq!(match_supported_language(&["en-US", "en-GB"]), None);
        assert_eq!(match_supported_language::<&str>(&[]), None);

        let resolved = resolve_system_language();
        assert!(matches!(resolved, "zh-Hans" | "zh-Hant" | "ja"));
    }

    #[test]
    fn parse_multi_sz_stops_at_double_nul_and_handles_edge_endings() {
        let mut buf: Vec<u16> = "en-US\0zh-TW\0\0".encode_utf16().collect();
        buf.extend("zh-CN".encode_utf16());
        assert_eq!(parse_multi_sz(&buf), vec!["en-US", "zh-TW"]);

        let single_tail: Vec<u16> = "ja-JP\0".encode_utf16().collect();
        assert_eq!(parse_multi_sz(&single_tail), vec!["ja-JP"]);

        let no_nul: Vec<u16> = "zh-HK".encode_utf16().collect();
        assert_eq!(parse_multi_sz(&no_nul), vec!["zh-HK"]);

        assert!(parse_multi_sz(&[]).is_empty());
    }

    #[test]
    fn unknown_warning_falls_back_to_raw_code() {
        let _guard = LANG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        apply_preference("zh-Hans");
        assert_eq!(format_warning("Tsf/Unknown", &[]), "Tsf/Unknown");
        assert_eq!(
            format_warning("Tsf/GetLanguageListFailed", &["0x80004005".into()]),
            "GetLanguageList 失败: 0x80004005"
        );
    }
}

#[cfg(test)]
mod completeness_tests {
    use super::*;

    fn placeholders(text: &str) -> Vec<String> {
        let mut found = Vec::new();
        let mut rest = text;
        while let Some(start) = rest.find('{') {
            rest = &rest[start..];
            if let Some(end) = rest.find('}') {
                let token = &rest[..=end];
                if token.len() >= 3
                    && token[1..token.len() - 1]
                        .chars()
                        .all(|c| c.is_ascii_digit())
                {
                    found.push(token.to_string());
                }
                rest = &rest[end + 1..];
            } else {
                break;
            }
        }
        found.sort();
        found
    }

    #[test]
    fn all_languages_share_identical_key_sets_and_placeholders() {
        let tables = tables();
        let base = &tables[language::CHINESE_SIMPLIFIED];
        assert_eq!(base.len(), 104);
        for code in [language::CHINESE_TRADITIONAL, language::JAPANESE] {
            let other = &tables[code];
            assert_eq!(other.len(), base.len(), "{code} 键数量不一致");
            for (key, text) in base {
                let translated = other
                    .get(key)
                    .unwrap_or_else(|| panic!("{code} 缺少键 {key}"));
                assert!(!translated.trim().is_empty(), "{code} 键 {key} 为空串");
                assert_eq!(
                    placeholders(text),
                    placeholders(translated),
                    "{code} 键 {key} 占位符集合与简中不一致"
                );
            }
        }
    }
}
