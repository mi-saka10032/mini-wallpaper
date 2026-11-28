//! 目录监听控制项：`enabled` 开关 + 每路径定时周期。
//!
//! - `enabled DEFAULT 0`：新目录默认**不开启**后台扫描，用户在弹窗里显式打开。
//!   存量行也保持 0（不回填），避免升级后悄悄开始扫老目录。
//! - `scan_interval_ms DEFAULT 300000`：5 分钟；每个目录独立周期，
//!   由 `WatchedFolderTask` 自己 sleep，不再有全局 interval 设置。
//! - `down()` 沿用项目约定：生产环境不回滚。

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // SQLite 不支持一条 ALTER 带多个 ADD COLUMN，必须拆开。
        manager
            .alter_table(
                Table::alter()
                    .table(WatchedFolders::Table)
                    .add_column(
                        ColumnDef::new(WatchedFolders::Enabled)
                            .integer()
                            .not_null()
                            .default(0),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(WatchedFolders::Table)
                    .add_column(
                        ColumnDef::new(WatchedFolders::ScanIntervalMs)
                            .integer()
                            .not_null()
                            .default(300_000),
                    )
                    .to_owned(),
            )
            .await?;
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

#[derive(DeriveIden)]
enum WatchedFolders {
    Table,
    Enabled,
    ScanIntervalMs,
}
