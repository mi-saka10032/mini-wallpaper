use std::sync::Arc;

use tauri::State;
use tokio::sync::Mutex;

use crate::application::{self, AppServices};
use crate::context::AppContext;
use crate::dto::backup_dto::{ExportBackupRequest, ImportBackupRequest};
use crate::dto::Validated;
use crate::tasks::registry::TaskRegistry;

use super::error::CommandResult;

/// 导出备份到指定路径
#[tauri::command]
pub async fn export_backup(
    ctx: State<'_, Arc<AppContext>>,
    req: Validated<ExportBackupRequest>,
) -> CommandResult<String> {
    Ok(application::backup::export_backup(ctx.inner(), req.into_inner().output_path).await?)
}

/// 从 zip 文件导入备份
#[tauri::command]
pub async fn import_backup(
    ctx: State<'_, Arc<AppContext>>,
    scheduler: State<'_, Arc<Mutex<TaskRegistry>>>,
    req: Validated<ImportBackupRequest>,
) -> CommandResult<u64> {
    let svc = AppServices::new(ctx.inner(), scheduler.inner());
    Ok(application::backup::import_backup(&svc, req.into_inner().zip_path).await?)
}

/// 获取应用数据总大小（字节）
#[tauri::command]
pub async fn get_data_size(ctx: State<'_, Arc<AppContext>>) -> CommandResult<u64> {
    Ok(application::backup::get_data_size(ctx.inner()).await?)
}
