//! 应用级业务服务：数据目录、持久化初始化与迁移、语言偏好读写、配置写入。

use std::path::PathBuf;

use crate::error::{AppError, AppResult};
use crate::gameconfig;
use crate::language;
use crate::models::InputMethodDefinition;
use crate::state::AppState;
use crate::storage;

/// 与 Tauri 版共享的数据目录（`tauri.conf.json` 的 identifier 为 `com.blazesnow.wowsime`），
/// 保证从 Tauri 版切到 GPUI 版时自动沿用原有 `settings.db`。
pub fn default_data_dir() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|s| !s.is_empty()) {
        return PathBuf::from(appdata).join("com.blazesnow.wowsime");
    }
    if let Some(profile) = std::env::var_os("USERPROFILE").filter(|s| !s.is_empty()) {
        return PathBuf::from(profile)
            .join("AppData")
            .join("Roaming")
            .join("com.blazesnow.wowsime");
    }
    std::env::temp_dir().join("com.blazesnow.wowsime")
}

/// 打开设置库并完成旧版迁移（与 Tauri `lib.rs` setup 顺序一致）。
pub fn open_app_state() -> anyhow::Result<AppState> {
    let data_dir = default_data_dir();
    std::fs::create_dir_all(&data_dir)?;
    let db = storage::open(&AppState::db_path(&data_dir))?;

    if let Some(legacy_dir) = storage::legacy_local_state_dir() {
        let _ = storage::migrate_legacy_data(&db, &legacy_dir);
    }
    let _ = storage::set_setting(
        &db,
        storage::SETTING_SCHEMA_VERSION,
        storage::CURRENT_SCHEMA_VERSION,
    );

    Ok(AppState {
        data_dir,
        db: std::sync::Mutex::new(db),
    })
}

/// 读取语言偏好；非法值回退 `auto`（与后端 `get_language_preference` 一致）。
pub fn get_language_preference(state: &AppState) -> String {
    let Ok(conn) = state.db.lock() else {
        return language::AUTOMATIC.to_string();
    };
    let stored = storage::get_setting(&conn, storage::SETTING_LANGUAGE, language::AUTOMATIC);
    if language::is_supported_mode(&stored) {
        stored
    } else {
        language::AUTOMATIC.to_string()
    }
}

/// 写入语言偏好（写库前归一化）。
pub fn set_language_preference(state: &AppState, mode: &str) -> rusqlite::Result<()> {
    let normalized = language::normalize_mode(mode);
    let conn = state
        .db
        .lock()
        .map_err(|_| rusqlite::Error::InvalidPath("db lock poisoned".into()))?;
    storage::set_setting(&conn, storage::SETTING_LANGUAGE, normalized)
}

/// 读取当前选中的游戏路径。
pub fn get_selected_game_path(state: &AppState) -> String {
    state
        .db
        .lock()
        .map(|conn| storage::get_setting(&conn, storage::SETTING_SELECTED_GAME_PATH, ""))
        .unwrap_or_default()
}

/// 保存当前选中的游戏路径。
pub fn save_selected_game_path(state: &AppState, path: &str) -> rusqlite::Result<()> {
    let conn = state
        .db
        .lock()
        .map_err(|_| rusqlite::Error::InvalidPath("db lock poisoned".into()))?;
    storage::set_setting(&conn, storage::SETTING_SELECTED_GAME_PATH, path)
}

/// 写入配置文件；错误码与 Tauri `write_config_files_inner` 完全一致。
pub fn write_config_files(
    game_root: &str,
    input_methods: &[InputMethodDefinition],
) -> AppResult<usize> {
    if input_methods.is_empty() {
        return Err(AppError::new("ErrorNoInputMethodSelected"));
    }
    let targets = gameconfig::resolve_target_config_files(game_root);
    if targets.is_empty() {
        return Err(AppError::new("ErrorBinVersionDirectoryNotFound"));
    }
    gameconfig::write_config_files(&targets, input_methods)
        .map_err(|failure| AppError::with_detail("ErrorWriteConfigFailed", failure.to_string()))?;
    Ok(targets.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ImeCategory;
    use std::fs;

    fn temp_root(tag: &str) -> PathBuf {
        let temp =
            std::env::temp_dir().join(format!("wows-ime-gpui-svc-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(&temp).unwrap();
        temp
    }

    fn definition(name: &str) -> InputMethodDefinition {
        InputMethodDefinition {
            display_name: name.to_string(),
            category: ImeCategory::ChineseSimplified,
        }
    }

    #[test]
    fn write_rejects_empty_selection_before_touching_disk() {
        let root = temp_root("empty");
        let err = write_config_files(root.to_str().unwrap(), &[]).unwrap_err();
        assert_eq!(err.code, "ErrorNoInputMethodSelected");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn write_rejects_missing_numeric_version_dir() {
        let root = temp_root("noversion");
        fs::create_dir_all(root.join("bin").join("patch")).unwrap();
        let err =
            write_config_files(root.to_str().unwrap(), &[definition("微软拼音")]).unwrap_err();
        assert_eq!(err.code, "ErrorBinVersionDirectoryNotFound");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn write_persists_utf8_without_bom_to_all_version_dirs() {
        let root = temp_root("ok");
        fs::create_dir_all(root.join("bin").join("12345")).unwrap();
        fs::create_dir_all(root.join("bin").join("987654")).unwrap();

        let count =
            write_config_files(root.to_str().unwrap(), &[definition("搜狗 & 拼音")]).unwrap();
        assert_eq!(count, 2);
        for version in ["12345", "987654"] {
            let bytes = fs::read(
                root.join("bin")
                    .join(version)
                    .join("res_mods")
                    .join("ime_config.xml"),
            )
            .unwrap();
            assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "不应包含 BOM");
            let text = String::from_utf8(bytes).unwrap();
            assert!(text.contains("搜狗 &amp; 拼音"), "{text}");
        }
        let _ = fs::remove_dir_all(&root);
    }
}
