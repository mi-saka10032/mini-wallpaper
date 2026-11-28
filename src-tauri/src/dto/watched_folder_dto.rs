use garde::Validate;
use serde::Deserialize;

/// opener 选中的目录绝对路径
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct AddWatchedFolderRequest {
    #[garde(length(chars, min = 1))]
    pub path: String,
}

#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct RemoveWatchedFolderRequest {
    #[garde(range(min = 1))]
    pub id: i32,
}

#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct SyncWatchedFolderRequest {
    #[garde(range(min = 1))]
    pub collection_id: i32,
}

/// 主窗口当前 active 夹 id（可能为 0 或负值视图），不做范围校验
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct SetActiveViewRequest {
    #[garde(skip)]
    pub active_id: i32,
}

/// 开启 / 关闭某个监听目录的后台定时扫描
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct SetWatchedEnabledRequest {
    #[garde(range(min = 1))]
    pub id: i32,
    #[garde(skip)]
    pub enabled: bool,
}

/// 修改单个目录的扫描周期
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct SetWatchedIntervalRequest {
    #[garde(range(min = 1))]
    pub id: i32,
    /// 毫秒；前端只提供有限选项，后端再 clamp 一次防篡改
    #[garde(skip)]
    pub interval_ms: i64,
}

#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct DeleteWatchedWallpapersRequest {
    #[garde(length(min = 1))]
    pub ids: Vec<i32>,
}
