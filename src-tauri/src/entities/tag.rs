use sea_orm::entity::prelude::*;
use sea_orm::Set;
use serde::{Deserialize, Serialize};

use crate::utils::time::now_str;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "tags")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    /// 标签名（全表唯一，见 m008 的 unique index）。
    /// 新建后不可修改：它是 smart 规则「按 id 引用」之外的展示锚点，
    /// 且与 tag 收藏夹名初始同源（见 m014）。
    pub name: String,
    /// 绑定的标签收藏夹 id（0 = 未绑定，m014 引入）。
    /// tag 与 tag collection 严格 1:1：非零值全表唯一（partial unique index），
    /// 删除标签夹时据此 O(1) 反查 tag，无需解析 rule_json。
    pub collection_id: i32,
    pub created_at: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

#[async_trait::async_trait]
impl ActiveModelBehavior for ActiveModel {
    async fn before_save<C>(mut self, _db: &C, insert: bool) -> Result<Self, DbErr>
    where
        C: ConnectionTrait,
    {
        // tag 只有 created_at，且从不 update，仅 insert 时按需填充（保留显式哨兵值）
        if insert && self.created_at.is_not_set() {
            self.created_at = Set(now_str());
        }
        Ok(self)
    }
}
