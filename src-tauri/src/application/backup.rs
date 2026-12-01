//! 备份与恢复用例：导出 / 导入（含锁、进度、停任务、换库、重启）/ 体积统计。

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use log::info;
use tauri::Manager;

use super::AppServices;
use crate::context::AppContext;
use crate::events::{BackupProgressPayload, TypedEmit};
use crate::services::backup_service;
use crate::utils::fs::ensure_dir;
use crate::utils::progress_io::ByteProgressFn;

/// 导出备份到指定路径（通过 SQLite VACUUM INTO 快照隔离 WAL）。
pub async fn export_backup(ctx: &AppContext, output_path: String) -> Result<String> {
    let _guard = ctx
        .backup_lock
        .try_lock()
        .map_err(|_| anyhow::anyhow!("已有备份任务正在执行，请等待完成后再试"))?;

    let app_data_dir = ctx.app_handle.path().app_data_dir()?;
    let snapshot_dir =
        std::env::temp_dir().join(format!("mini-wallpaper-backup-{}", std::process::id()));
    let snapshot = snapshot_dir.join("app.db");
    if let Err(error) = backup_service::snapshot_database(&ctx.db, &snapshot).await {
        let _ = std::fs::remove_dir_all(&snapshot_dir);
        return Err(error);
    }

    let handle = ctx.app_handle.clone();
    let progress_cb: Option<ByteProgressFn> = Some(Box::new(move |current, total| {
        let _ = handle.typed_emit(&BackupProgressPayload { current, total });
    }));

    // 在 blocking 线程中执行 IO 密集操作。压缩包里的 app.db 是上面的快照，
    // 不读取正在使用的数据库文件和它的 WAL。
    let out = output_path.clone();
    let export_result = tokio::task::spawn_blocking(move || {
        backup_service::export_backup(
            &app_data_dir,
            &snapshot,
            std::path::Path::new(&out),
            progress_cb,
        )
    })
    .await;
    let _ = std::fs::remove_dir_all(&snapshot_dir);
    export_result.context("备份导出任务被取消")??;

    Ok(output_path)
}

/// 从 zip 文件导入备份：暂存解压 → 停后台任务 → 清牌堆 → 关 DB → 原子替换 → 延迟重启。
pub async fn import_backup(svc: &AppServices<'_>, zip_path: String) -> Result<u64> {
    let ctx = svc.ctx;
    let _guard = ctx
        .backup_lock
        .try_lock()
        .map_err(|_| anyhow::anyhow!("已有备份任务正在执行，请等待完成后再试"))?;

    let app_data_dir = ctx.app_handle.path().app_data_dir()?;
    // 临时目录放在应用目录内，后续 rename 与数据库在同一卷上。
    let staging = app_data_dir.join(".backup-import-staging");
    if staging.exists() {
        std::fs::remove_dir_all(&staging).context("清理旧备份暂存目录失败")?;
    }
    ensure_dir(&staging)?;

    let handle = ctx.app_handle.clone();
    let progress_cb: Option<ByteProgressFn> = Some(Box::new(move |current, total| {
        let _ = handle.typed_emit(&BackupProgressPayload { current, total });
    }));

    let staging_for_extract = staging.clone();
    let extracted = tokio::task::spawn_blocking(move || {
        backup_service::import_backup(
            &staging_for_extract,
            std::path::Path::new(&zip_path),
            progress_cb,
        )
    })
    .await;
    let count = match extracted {
        Ok(Ok(count)) => count,
        Ok(Err(error)) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(error);
        }
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            bail!("备份解压任务被取消: {error}");
        }
    };

    // 先停掉会写库的后台任务，再关闭共享连接，最后才替换数据库文件。
    // 连接池固定 1 条且关闭后不会重开（见 context/db.rs），所以安装成功后必须重启进程，
    // 否则 AppContext 仍注册在 Tauri state 里、后续所有 command 都会拿到已关闭的连接。
    svc.scheduler.lock().await.stop_all();
    // 整库替换后旧牌堆里的 id 全部失效；正常路径会 restart 清空内存，
    // 这里显式清一次，保证即便重启失败也不会留下指向旧库的序列。
    ctx.play_queues().clear();
    if let Err(error) = ctx.db.close_by_ref().await {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error.into());
    }

    let staging_for_install = staging.clone();
    let app_data_for_install = app_data_dir.clone();
    let installed = tokio::task::spawn_blocking(move || {
        backup_service::install_staged_backup(&staging_for_install, &app_data_for_install)
    })
    .await;
    let _ = std::fs::remove_dir_all(&staging);
    installed.context("备份安装任务被取消")??;

    info!("备份导入完成（{count} 个文件），即将重启应用以重建数据库连接");

    let handle = ctx.app_handle.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
        handle.restart();
    });

    Ok(count)
}

/// 获取应用数据总大小（字节）；WalkDir 放入 blocking 线程池避免阻塞 async runtime。
pub async fn get_data_size(ctx: &AppContext) -> Result<u64> {
    let app_data_dir: PathBuf = ctx.app_handle.path().app_data_dir()?;
    tokio::task::spawn_blocking(move || backup_service::get_data_size(&app_data_dir))
        .await
        .context("统计数据体积任务被取消")
}
