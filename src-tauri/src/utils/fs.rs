use std::path::Path;

use anyhow::{Context, Result};

/// 确保目录存在（已存在则跳过，幂等且无 TOCTOU 竞态）。
pub fn ensure_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("Failed to create directory: {}", dir.display()))
}
