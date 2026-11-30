use garde::Validate;
use serde::Deserialize;

/// 导入壁纸请求
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct ImportWallpapersRequest {
    /// 文件路径列表：非空
    #[garde(length(min = 1))]
    pub paths: Vec<String>,
}

/// 批量删除壁纸请求
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct DeleteWallpapersRequest {
    /// 壁纸 ID 列表：非空
    #[garde(length(min = 1))]
    pub ids: Vec<i32>,
}

/// 重命名壁纸请求（只改应用显示名，不动文件名 / file_path / source_key）
#[derive(Debug, Deserialize, Validate)]
#[serde(rename_all = "camelCase")]
pub struct RenameWallpaperRequest {
    #[garde(range(min = 1))]
    pub id: i32,
    /// 名称：trim 后 1~200 个字符
    #[garde(length(chars, min = 1, max = 200))]
    pub name: String,
}
