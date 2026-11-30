//! 标签收藏夹的数据层操作。
//!
//! 标签夹与 tag 一一绑定：collection.kind = "tag"，rule_json 固定为
//! 一条 `tag includes_any [tag_id]`。成员由规则引擎实时求值，不物化。
//!
//! 删除标签夹是唯一删 tag 的入口（tag 自身不提供删除命令）：
//! 事务内同时清洗所有 smart 规则里指向该 tag id 的条件。

use anyhow::{bail, Result};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set,
    TransactionTrait,
};

use crate::entities::{collection, collection_wallpaper, tag, wallpaper_tag};
use crate::services::smart_rule::SmartRule;

/// 构造单 tag 规则 JSON（与 m014 存量迁移写入的格式一致）。
fn single_tag_rule(tag_id: i32) -> Result<String> {
    Ok(format!(
        r#"{{"version":1,"combinator":"and","rules":[{{"field":"tag","op":"includes_any","value":[{tag_id}]}}]}}"#
    ))
}

/// 新建标签收藏夹：原子创建 tag + collection（含固定规则）。
/// tag 名全表唯一（m008 unique index），撞名由数据库约束拒绝。
pub async fn create(db: &DatabaseConnection, name: &str) -> Result<collection::Model> {
    let name = name.trim();
    if name.is_empty() {
        bail!("标签名不能为空");
    }
    // 先查重给出友好提示（唯一索引仍是最终兜底）
    let exists = tag::Entity::find()
        .filter(tag::Column::Name.eq(name))
        .one(db)
        .await?;
    if exists.is_some() {
        bail!("标签「{name}」已存在");
    }

    let txn = db.begin().await?;
    let tag_model = tag::ActiveModel {
        name: Set(name.to_string()),
        ..Default::default()
    }
    .insert(&txn)
    .await?;

    let model = collection::ActiveModel {
        name: Set(name.to_string()),
        // 追加到 tag 组末尾；组级重排由 reorder_collections 统一处理
        sort_order: Set(0),
        is_builtin: Set(0),
        kind: Set("tag".to_string()),
        rule_json: Set(Some(single_tag_rule(tag_model.id)?)),
        ..Default::default()
    }
    .insert(&txn)
    .await?;

    // 回填双向绑定：tag.collection_id 是 1:1 关系的显式外键。
    // 0 是新建事务的中间态，提交后必定指向本 collection。
    let mut tag_active: tag::ActiveModel = tag_model.into();
    tag_active.collection_id = Set(model.id);
    tag_active.update(&txn).await?;

    txn.commit().await?;
    Ok(model)
}

/// 删除标签收藏夹：删 collection + 关联 + tag + 清洗所有 smart 规则中的该 tag。
///
/// 绑定 tag 由 `tags.collection_id` 显式外键反查（O(1)，不解析 rule_json）；
/// 早期数据未回填绑定的按 rule_json 兜底解析。清洗范围限定 kind=smart。
pub async fn delete(db: &DatabaseConnection, collection_id: i32) -> Result<()> {
    let model = collection::Entity::find_by_id(collection_id)
        .one(db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("标签收藏夹不存在: {collection_id}"))?;
    if model.kind != "tag" {
        bail!("收藏夹 {collection_id} 不是标签收藏夹");
    }

    // 首选显式外键反查；未回填的早期数据退回解析 rule_json。
    let tag_id: Option<i32> = tag::Entity::find()
        .filter(tag::Column::CollectionId.eq(collection_id))
        .one(db)
        .await?
        .map(|t| t.id)
        .or_else(|| {
            model.rule_json.as_deref().and_then(|json| {
                let rule = SmartRule::parse_for_display(json).ok()?;
                let item = rule.rules.first()?;
                if item.field != "tag" {
                    return None;
                }
                let ids: Vec<i32> = serde_json::from_value(item.value.clone()).ok()?;
                ids.first().copied()
            })
        });

    let txn = db.begin().await?;

    // 1. 清洗所有 smart 规则中指向该 tag 的条件
    if let Some(tag_id) = tag_id {
        let smart_collections = collection::Entity::find()
            .filter(collection::Column::Kind.eq("smart"))
            .all(&txn)
            .await?;
        for smart in smart_collections {
            let Some(json) = smart.rule_json.as_deref() else {
                continue;
            };
            let Ok(mut rule) = SmartRule::parse_for_display(json) else {
                // 非法 JSON 历史数据跳过，不动它
                continue;
            };
            let mut changed = false;
            let mut kept = Vec::with_capacity(rule.rules.len());
            for mut item in rule.rules {
                if item.field != "tag" {
                    kept.push(item);
                    continue;
                }
                let Ok(mut ids) = serde_json::from_value::<Vec<i32>>(item.value.clone()) else {
                    kept.push(item);
                    continue;
                };
                let before = ids.len();
                ids.retain(|&id| id != tag_id);
                if ids.len() == before {
                    kept.push(item);
                    continue;
                }
                changed = true;
                if ids.is_empty() {
                    continue; // 该条件空了，整条移除
                }
                item.value = serde_json::to_value(ids)?;
                kept.push(item);
            }
            rule.rules = kept;
            if changed {
                let mut active: collection::ActiveModel = smart.into();
                // 空 rules 合法写入：展示路径已放宽（parse_for_display + 恒假条件）
                active.rule_json = Set(Some(serde_json::to_string(&rule)?));
                active.update(&txn).await?;
            }
        }
    }

    // 2. 清 collection_wallpapers 关联（tag 夹本身不物化成员，兜底清理）
    collection_wallpaper::Entity::delete_many()
        .filter(collection_wallpaper::Column::CollectionId.eq(collection_id))
        .exec(&txn)
        .await?;
    // 3. 清 monitor_configs 引用
    crate::entities::monitor_config::Entity::update_many()
        .col_expr(
            crate::entities::monitor_config::Column::CollectionId,
            sea_orm::sea_query::Expr::value(sea_orm::Value::Int(None)),
        )
        .filter(crate::entities::monitor_config::Column::CollectionId.eq(collection_id))
        .exec(&txn)
        .await?;
    // 4. 删 collection
    collection::Entity::delete_by_id(collection_id)
        .exec(&txn)
        .await?;
    // 5. 删 tag + 其所有 wallpaper_tags 关联
    if let Some(tag_id) = tag_id {
        wallpaper_tag::Entity::delete_many()
            .filter(wallpaper_tag::Column::TagId.eq(tag_id))
            .exec(&txn)
            .await?;
        tag::Entity::delete_by_id(tag_id).exec(&txn).await?;
    }

    txn.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use sea_orm::{
        ActiveModelTrait, ColumnTrait, Database, DatabaseConnection, EntityTrait, QueryFilter, Set,
    };
    use sea_orm_migration::MigratorTrait;

    use super::{create, delete};
    use crate::entities::{collection, tag};
    use crate::migration::Migrator;

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "mini-wallpaper-tag-collection-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    async fn test_db(root: &TempDir) -> DatabaseConnection {
        let path = root.0.join("app.db");
        let db = Database::connect(format!("sqlite:{}?mode=rwc", path.display()))
            .await
            .unwrap();
        Migrator::up(&db, None).await.unwrap();
        db
    }

    /// 删除标签夹：本夹、tag 本体都删掉；引用该 tag 的 smart 规则被清空，
    /// 无关的 tag 条件保留。
    #[tokio::test]
    async fn delete_tag_collection_cleans_smart_rules() {
        let root = TempDir::new();
        let db = test_db(&root).await;

        let tag_collection = create(&db, "风景").await.unwrap();
        // 新建事务必须回填双向绑定：tag.collection_id 指向刚建的 collection
        let bound = tag::Entity::find()
            .filter(tag::Column::Name.eq("风景"))
            .one(&db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(bound.collection_id, tag_collection.id);
        let tag_id: i32 = serde_json::from_str::<crate::services::smart_rule::SmartRule>(
            tag_collection.rule_json.as_deref().unwrap(),
        )
        .unwrap()
        .rules[0]
            .value
            .as_array()
            .unwrap()[0]
            .as_i64()
            .unwrap() as i32;
        let other_tag_id = tag::ActiveModel {
            name: Set("其他".to_string()),
            ..Default::default()
        }
        .insert(&db)
        .await
        .unwrap()
        .id;

        // 两条 smart 规则：一条引用被删 tag（应被清空），一条引用其它 tag（保留）
        let rule_with = format!(
            r#"{{"version":1,"combinator":"and","rules":[{{"field":"tag","op":"includes_any","value":[{tag_id}]}}]}}"#
        );
        let rule_other = format!(
            r#"{{"version":1,"combinator":"and","rules":[{{"field":"tag","op":"includes_any","value":[{other_tag_id}]}}]}}"#
        );
        for (name, rule) in [("含被删标签", rule_with), ("其它标签", rule_other)] {
            collection::ActiveModel {
                name: Set(name.to_string()),
                sort_order: Set(1),
                is_builtin: Set(0),
                kind: Set("smart".to_string()),
                rule_json: Set(Some(rule)),
                ..Default::default()
            }
            .insert(&db)
            .await
            .unwrap();
        }

        delete(&db, tag_collection.id).await.unwrap();

        assert!(collection::Entity::find_by_id(tag_collection.id)
            .one(&db)
            .await
            .unwrap()
            .is_none());
        assert!(tag::Entity::find_by_id(tag_id)
            .one(&db)
            .await
            .unwrap()
            .is_none());

        let smarts = collection::Entity::find()
            .filter(collection::Column::Kind.eq("smart"))
            .all(&db)
            .await
            .unwrap();
        let cleaned = smarts.iter().find(|m| m.name == "含被删标签").unwrap();
        let parsed = crate::services::smart_rule::SmartRule::parse_for_display(
            cleaned.rule_json.as_deref().unwrap(),
        )
        .unwrap();
        assert!(parsed.rules.is_empty(), "被引用的 tag 条件应被清空");
        let kept = smarts.iter().find(|m| m.name == "其它标签").unwrap();
        let parsed_kept = crate::services::smart_rule::SmartRule::parse_for_display(
            kept.rule_json.as_deref().unwrap(),
        )
        .unwrap();
        assert_eq!(parsed_kept.rules.len(), 1, "无关规则不受影响");
    }

    /// tag 夹成员由 rule_json 实时求值（不物化），打了 tag 的壁纸必须出现。
    #[tokio::test]
    async fn tag_collection_resolves_tagged_wallpapers() {
        use crate::entities::wallpaper;
        use crate::services::collection_service;

        let root = TempDir::new();
        let db = test_db(&root).await;
        let tag_collection = create(&db, "风景").await.unwrap();

        let wallpaper = wallpaper::ActiveModel {
            name: Set("tagged.png".to_string()),
            r#type: Set("image".to_string()),
            file_path: Set("wallpapers/tagged.png".to_string()),
            ..Default::default()
        }
        .insert(&db)
        .await
        .unwrap();
        // 用 tag 名打标签（resolve-or-create 会复用刚建的 tag）
        crate::services::tag_service::tag_wallpapers(
            &db,
            vec![wallpaper.id],
            vec!["风景".to_string()],
        )
        .await
        .unwrap();

        let members = collection_service::get_wallpapers(&db, tag_collection.id)
            .await
            .unwrap();
        assert_eq!(members.len(), 1, "tag 夹必须求值出打了该 tag 的壁纸");
        assert_eq!(members[0].id, wallpaper.id);
    }
}
