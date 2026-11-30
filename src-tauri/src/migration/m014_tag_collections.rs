//! 标签收藏夹：为每个标签建立一一绑定的智能收藏夹。
//!
//! ## 设计
//!
//! - `kind = "tag"` 是独立于 `manual` / `smart` / `watched` 的新类型，
//!   复用 `rule_json` 字段存一条固定规则：`tag includes_any [tag_id]`。
//!   成员实时求值，不物化；与 `smart` 共享规则引擎，但 kind 独立，
//!   使 UI 能区分「规则可编辑的智能夹」与「规则固定的标签夹」。
//! - `tags.collection_id` 是绑定的显式外键（0 = 未绑定）：
//!   新建事务内回填、删除时据此 O(1) 反查 tag，避免解析 rule_json 反推。
//!   partial unique index 保证 1:1——两个 tag 不能绑同一个 collection。
//! - `sort_order` 从 0 开始，按 kind 各自独立排序空间，不与其它 kind 冲突。
//!
//! ## 存量迁移
//!
//! 新装应用：tags 表为空，本迁移只加列。
//! 老用户升级：为每个存量 tag 建一条 kind=tag 的 collection + 单 tag 规则，
//! 并回填 `tags.collection_id`。用 `NOT EXISTS` 按 name 去重，可安全重跑。
//!
//! ## 兼容性
//!
//! `down()` 沿用项目约定：生产环境不回滚。

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // 1. tag → collection 的显式绑定列。默认 0 = 新建事务中间态。
        manager
            .alter_table(
                Table::alter()
                    .table(Tags::Table)
                    .add_column(
                        ColumnDef::new(Tags::CollectionId)
                            .integer()
                            .not_null()
                            .default(0),
                    )
                    .to_owned(),
            )
            .await?;

        let backend = manager.get_database_backend();
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

        // 2. partial unique index：非零 collection_id 全表唯一（1:1 的 tag → collection 侧）。
        // SeaQuery 的 Index DSL 不支持 WHERE，与 m006 的 builtin 索引一样走原生 SQL。
        manager
            .get_connection()
            .execute(sea_orm::Statement::from_string(
                backend,
                "CREATE UNIQUE INDEX IF NOT EXISTS \"idx-tags-collection-id\" \
                 ON tags (collection_id) WHERE collection_id != 0"
                    .to_string(),
            ))
            .await?;

        // 3. 为每个存量 tag 建一条 kind=tag 的 collection + 单 tag 规则。
        // NOT EXISTS 按 name 去重，即使迁移被人为重跑也不会重复插入。
        manager
            .get_connection()
            .execute(sea_orm::Statement::from_string(
                backend,
                format!(
                    "INSERT INTO collections (name, sort_order, created_at, updated_at, is_builtin, kind, rule_json) \
                     SELECT t.name, \
                            (SELECT COUNT(*) FROM collections c2 WHERE c2.kind = 'tag'), \
                            '{now}', '{now}', 0, 'tag', \
                            '{{\"version\":1,\"combinator\":\"and\",\"rules\":[{{\"field\":\"tag\",\"op\":\"includes_any\",\"value\":[' || t.id || ']}}]}}' \
                     FROM tags t \
                     WHERE NOT EXISTS (SELECT 1 FROM collections c WHERE c.kind = 'tag' AND c.name = t.name)"
                ),
            ))
            .await?;

        // 4. 回填绑定：按同名匹配 collection（name 即 tag 名，一一对应）。
        // 只回填尚未绑定（collection_id = 0）的 tag，重跑安全。
        manager
            .get_connection()
            .execute(sea_orm::Statement::from_string(
                backend,
                "UPDATE tags SET collection_id = ( \
                    SELECT c.id FROM collections c \
                    WHERE c.kind = 'tag' AND c.name = tags.name LIMIT 1 \
                 ) WHERE collection_id = 0 \
                   AND EXISTS (SELECT 1 FROM collections c WHERE c.kind = 'tag' AND c.name = tags.name)"
                    .to_string(),
            ))
            .await?;

        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        // 生产环境不支持回滚，如需变更请新建 migration
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Tags {
    Table,
    CollectionId,
}
