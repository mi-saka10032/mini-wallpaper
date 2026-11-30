//! 监听目录的 asset scope 授权（Tauri 进程内存态，重启需重放）。
//!
//! 不在 service 层：本模块依赖 AppHandle，属于平台适配。
//! 「删除时不撤销」是刻意的——forbidden_patterns 优先级高且不可覆盖，
//! 重选同一路径会永久自检失败。DB 记录已删，启动重放只授权有效路径。

use anyhow::{bail, Context, Result};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use tauri::Manager;

use crate::entities::watched_folder;

pub fn grant(app: &tauri::AppHandle, path: &str) -> Result<()> {
    let scope = app.asset_protocol_scope();
    scope
        .allow_directory(path, true)
        .with_context(|| format!("授权 asset scope 失败: {path}"))?;
    // 自检：allow 成功不代表 pattern 真的能匹配（路径大小写/短名差异）。
    if !scope.is_allowed(path) {
        bail!("asset scope 自检失败: {path}");
    }
    Ok(())
}

pub async fn restore(app: &tauri::AppHandle, db: &DatabaseConnection) -> Result<()> {
    let paths = watched_folder::Entity::find()
        .filter(watched_folder::Column::Valid.eq(1))
        .all(db)
        .await?;
    for folder in paths {
        if let Err(e) = grant(app, &folder.path) {
            log::warn!("[Watched] 恢复 asset scope 失败 {}: {e:#}", folder.path);
        }
    }
    Ok(())
}
