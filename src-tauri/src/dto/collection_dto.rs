use garde::Validate;
use serde::Deserialize;

/// 创建收藏夹请求
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct CreateCollectionRequest {
    /// 收藏夹名称：trim 后 1~32 个字符
    #[garde(length(chars, min = 1, max = 32))]
    pub name: String,
}

/// 重命名收藏夹请求
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct RenameCollectionRequest {
    /// 收藏夹 ID：正整数
    #[garde(range(min = 1))]
    pub id: i32,
    /// 收藏夹名称：trim 后 1~32 个字符
    #[garde(length(chars, min = 1, max = 32))]
    pub name: String,
}

/// 删除收藏夹请求
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct DeleteCollectionRequest {
    /// 收藏夹 ID：正整数
    #[garde(range(min = 1))]
    pub id: i32,
}

/// 获取收藏夹壁纸请求
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct GetCollectionWallpapersRequest {
    /// 收藏夹 ID：正整数
    #[garde(range(min = 1))]
    pub collection_id: i32,
}

/// 向收藏夹添加壁纸请求
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct AddWallpapersRequest {
    /// 收藏夹 ID：正整数
    #[garde(range(min = 1))]
    pub collection_id: i32,
    /// 壁纸 ID 列表：非空
    #[garde(length(min = 1))]
    pub wallpaper_ids: Vec<i32>,
}

/// 从收藏夹移除壁纸请求
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct RemoveWallpapersRequest {
    /// 收藏夹 ID：正整数
    #[garde(range(min = 1))]
    pub collection_id: i32,
    /// 壁纸 ID 列表：非空
    #[garde(length(min = 1))]
    pub wallpaper_ids: Vec<i32>,
}

/// 重新排序收藏夹列表请求（内置收藏夹不参与，由服务层守卫）
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct ReorderCollectionsRequest {
    /// 按新顺序排列的收藏夹 ID 列表（仅用户自建夹）：非空
    #[garde(length(min = 1))]
    pub collection_ids: Vec<i32>,
}

/// 重新排序收藏夹内壁纸请求
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct ReorderWallpapersRequest {
    /// 收藏夹 ID：正整数
    #[garde(range(min = 1))]
    pub collection_id: i32,
    /// 按新顺序排列的壁纸 ID 列表：非空
    #[garde(length(min = 1))]
    pub wallpaper_ids: Vec<i32>,
}

/// 切换壁纸收藏状态请求（内置「我喜欢」收藏夹）
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct ToggleFavoriteRequest {
    /// 壁纸 ID：正整数
    #[garde(range(min = 1))]
    pub wallpaper_id: i32,
}

/// 创建智能收藏夹请求
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct CreateSmartCollectionRequest {
    /// 收藏夹名称：trim 后 1~32 个字符
    #[garde(length(chars, min = 1, max = 32))]
    pub name: String,
    /// 规则 JSON（结构化 schema，后端二次白名单校验）：非空
    #[garde(length(min = 1))]
    pub rule_json: String,
}

/// 更新智能收藏夹规则请求
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSmartCollectionRequest {
    /// 收藏夹 ID：正整数
    #[garde(range(min = 1))]
    pub id: i32,
    /// 新名称（可选，为空则不改名）
    #[garde(inner(length(chars, min = 1, max = 32)))]
    pub name: Option<String>,
    /// 规则 JSON：非空
    #[garde(length(min = 1))]
    pub rule_json: String,
}

/// 预览规则命中数请求（未落库）
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct PreviewSmartCountRequest {
    /// 规则 JSON：非空
    #[garde(length(min = 1))]
    pub rule_json: String,
}

/// 新建标签收藏夹请求（同时创建绑定 tag）
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct CreateTagCollectionRequest {
    /// 标签名：trim 后 1~32 个字符，全表唯一
    #[garde(length(chars, min = 1, max = 32))]
    pub name: String,
}
