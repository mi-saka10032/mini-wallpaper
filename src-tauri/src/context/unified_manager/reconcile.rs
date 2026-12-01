//! reconcile 编排：读 DB 全量快照 → diff → 逐项派发 → 局部推进 observed。
//!
//! 从 mod.rs 拆出的独立功能块；纯算法在 `engine.rs`，这里只做编排与动作执行。
//! 失败项不推进 observed，下一轮 reconcile 自动重放（C2）。

use std::collections::HashSet;

use anyhow::Result;

use crate::context::unified_manager::engine::{
    diff_snapshots, patch_observed, plan_dispatch, ConfigDiff, DispatchAction, ReconcileScope,
};
use crate::dto::app_setting_dto::{keys as setting_keys, DEFAULT_DISPLAY_MODE};
use crate::events::VolumeChangedPayload;
use crate::platform::wallpaper_renderer::DisplayMode;
use crate::services::{app_setting_service, monitor_config_service};

use super::{action_monitor_id, build_snapshot};

/// 过滤掉派发失败显示器对应的 diff，使失败项在 observed 中保留旧值，
/// 下一轮 reconcile 自动重新产出并重试（C2 重试语义）。
fn filter_applied_diffs(
    diffs: &[ConfigDiff],
    failed_monitors: &HashSet<String>,
) -> Vec<ConfigDiff> {
    if failed_monitors.is_empty() {
        return diffs.to_vec();
    }
    diffs
        .iter()
        .filter(|diff| match diff {
            ConfigDiff::MonitorAdded { monitor_id }
            | ConfigDiff::MonitorRemoved { monitor_id }
            | ConfigDiff::MonitorChanged { monitor_id, .. } => {
                !failed_monitors.contains(monitor_id)
            }
            ConfigDiff::DisplayModeChanged { .. } | ConfigDiff::VolumeChanged { .. } => true,
        })
        .cloned()
        .collect()
}
impl super::UnifiedWallpaperManager {
    /// 一次 action 的唯一副作用入口：读 DB 全量快照 → diff → 派发 → 局部推进 observed。
    ///
    /// `scope` 由写入源按事务实际改动的 monitor_id 推导；global 级 action 传 `All`。
    /// 派发失败的动作不推进对应 observed，下一次 reconcile 会重新 diff 出来重试（C2）。
    /// 整个方法由 AppContext 的 Mutex 保证串行，不与其它 reconcile 交错（C3）。
    pub async fn reconcile(&mut self, scope: ReconcileScope) -> Result<()> {
        let configs = monitor_config_service::get_all(&self.db).await?;
        let display_mode = app_setting_service::get(&self.db, setting_keys::DISPLAY_MODE)
            .await?
            .unwrap_or_else(|| DEFAULT_DISPLAY_MODE.to_string());
        let volume = app_setting_service::get(&self.db, setting_keys::GLOBAL_VOLUME)
            .await?
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(0);
        let desired = build_snapshot(&configs, display_mode, volume);

        let diffs = diff_snapshots(&self.observed, &desired, &scope);
        if diffs.is_empty() {
            return Ok(());
        }
        let actions = plan_dispatch(&diffs, &desired);

        // 先应用 display_mode 再执行逐屏动作：UpdateWallpaper / SetFitMode 会读
        // `self.display_mode` 计算解码目标尺寸与几何，必须在它们之前切到新模式。
        let display_mode_changed = diffs
            .iter()
            .any(|d| matches!(d, ConfigDiff::DisplayModeChanged { .. }));
        if display_mode_changed {
            if let Some(mode) = DisplayMode::parse(&desired.global.display_mode) {
                self.set_display_mode(mode);
            }
            self.broadcast_display_mode_changed(&desired.global.display_mode);
        }

        // 同步模式（mirror/extend）按 desired 的 display_mode 判断：
        // 刚切到同步模式的这一次 diff 就要按新模式整组下发。
        let is_sync = matches!(desired.global.display_mode.as_str(), "mirror" | "extend");

        let mut target_set_changed = false;
        let mut failed_monitors: HashSet<String> = HashSet::new();
        for action in actions {
            let monitor_id_for_log = action_monitor_id(&action).map(str::to_string);
            match self.dispatch_one(action, is_sync).await {
                Ok(()) => {
                    if monitor_id_for_log.is_some() {
                        target_set_changed = true;
                    }
                }
                Err(err) => {
                    log::error!(
                        "[UnifiedWallpaperManager] 派发失败 monitor={:?}: {:#}",
                        monitor_id_for_log,
                        err
                    );
                    if let Some(mid) = monitor_id_for_log {
                        failed_monitors.insert(mid);
                    }
                }
            }
        }
        // 建窗/销毁或 display_mode 变化后统一重算并推送一次 extend viewport。
        if target_set_changed || display_mode_changed {
            self.push_extend_viewports().await;
        }

        // 全部动作执行完后才推进 observed；派发失败的显示器不计入 applied，
        // 下一轮 reconcile 会重新产出对应 diff 重试（C2 重试语义）。
        let applied = filter_applied_diffs(&diffs, &failed_monitors);
        patch_observed(&mut self.observed, &desired, &applied);
        Ok(())
    }

    /// 执行单个派发动作。每个动作独立处理错误，避免一条失败阻断其它屏。
    async fn dispatch_one(&mut self, action: DispatchAction, is_sync: bool) -> Result<()> {
        match action {
            DispatchAction::SetFitMode {
                monitor_id,
                fit_mode,
            } => {
                self.set_fit_mode(&monitor_id, Some(&fit_mode), is_sync)
                    .await;
            }
            DispatchAction::UpdateWallpaper {
                monitor_id,
                wallpaper_id,
            } => {
                self.update_wallpaper(&monitor_id, wallpaper_id, is_sync)
                    .await;
            }
            DispatchAction::ClearWallpaper { monitor_id } => {
                self.clear_wallpaper(&monitor_id, is_sync).await;
            }
            DispatchAction::EnsureTarget {
                monitor_id,
                wallpaper_id,
                fit_mode: _,
            } => {
                let Some(rect) = self.slots.get(&monitor_id).map(|slot| slot.rect) else {
                    anyhow::bail!("显示器 {} 未登记几何，无法创建渲染目标", monitor_id);
                };
                self.register_monitor(&monitor_id, rect);
                if let Some(wallpaper_id) = wallpaper_id {
                    self.ensure_target(&monitor_id, rect, wallpaper_id).await?;
                }
                self.slots
                    .entry(monitor_id)
                    .and_modify(|slot| slot.has_target = true);
            }
            DispatchAction::DestroyTarget { monitor_id } => {
                self.destroy_target(&monitor_id).await;
                if let Some(slot) = self.slots.get_mut(&monitor_id) {
                    slot.has_target = false;
                }
            }
            DispatchAction::SetDisplayMode { .. } => {
                // 在 reconcile 里统一处理（需要在所有 set_fit_mode 之前执行）
            }
            DispatchAction::SetVolume { volume } => {
                self.set_volume(volume);
                let payload = VolumeChangedPayload {
                    volume: volume as f64,
                };
                let _ = self.broadcast(&payload);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::filter_applied_diffs;
    use crate::context::unified_manager::engine::{ConfigDiff, MonitorField};

    #[test]
    fn failed_monitor_diffs_are_excluded_for_c2_retry() {
        let diffs = vec![
            ConfigDiff::MonitorAdded {
                monitor_id: "DISPLAY1".to_string(),
            },
            ConfigDiff::MonitorChanged {
                monitor_id: "DISPLAY2".to_string(),
                fields: vec![MonitorField::WallpaperId],
            },
            ConfigDiff::DisplayModeChanged {
                from: "independent".to_string(),
                to: "extend".to_string(),
            },
        ];
        let failed: HashSet<String> = ["DISPLAY1".to_string()].into_iter().collect();

        let applied = filter_applied_diffs(&diffs, &failed);
        assert_eq!(applied.len(), 2);
        assert!(matches!(
            &applied[0],
            ConfigDiff::MonitorChanged { monitor_id, .. } if monitor_id == "DISPLAY2"
        ));
        assert!(matches!(
            &applied[1],
            ConfigDiff::DisplayModeChanged { to, .. } if to == "extend"
        ));
    }
}
