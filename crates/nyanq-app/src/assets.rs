use gpui_kit::{AssetSource, Result, SharedString};
use nyanq_core::types::TrayStatus;
use std::borrow::Cow;

pub const STARTER_YAML: &str = include_str!("../../../resources/config/starter.yaml");
pub const APP_ICON_PNG: &[u8] = include_bytes!("../../../resources/icons/app-128.png");

const TRAY_DEFAULT_PNG: &[u8] = include_bytes!("../../../resources/icons/tray/default-64.png");
const TRAY_RULE_PNG: &[u8] = include_bytes!("../../../resources/icons/tray/rule-64.png");
const TRAY_GLOBAL_PNG: &[u8] = include_bytes!("../../../resources/icons/tray/global-64.png");
const TRAY_DIRECT_PNG: &[u8] = include_bytes!("../../../resources/icons/tray/direct-64.png");
const TRAY_TUN_PNG: &[u8] = include_bytes!("../../../resources/icons/tray/tun-64.png");

pub fn tray_icon_png(status: TrayStatus) -> &'static [u8] {
    match status {
        TrayStatus::Default => TRAY_DEFAULT_PNG,
        TrayStatus::Rule => TRAY_RULE_PNG,
        TrayStatus::Global => TRAY_GLOBAL_PNG,
        TrayStatus::Direct => TRAY_DIRECT_PNG,
        TrayStatus::Tun => TRAY_TUN_PNG,
    }
}

/// Combined asset source: embedded Nyan-Q PNGs + the complete GPUI Kit Lucide icon catalog.
#[derive(Clone, Copy, Debug, Default)]
pub struct NyanAssets;

impl AssetSource for NyanAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            "app/app.png" => Ok(Some(Cow::Borrowed(APP_ICON_PNG))),
            "app/tray-default.png" => Ok(Some(Cow::Borrowed(TRAY_DEFAULT_PNG))),
            "app/tray-rule.png" => Ok(Some(Cow::Borrowed(TRAY_RULE_PNG))),
            "app/tray-global.png" => Ok(Some(Cow::Borrowed(TRAY_GLOBAL_PNG))),
            "app/tray-direct.png" => Ok(Some(Cow::Borrowed(TRAY_DIRECT_PNG))),
            "app/tray-tun.png" => Ok(Some(Cow::Borrowed(TRAY_TUN_PNG))),
            _ => gpui_kit::assets::AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::AllAssets.list(path)
    }
}
