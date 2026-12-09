use crate::assets::tray_icon_rgba;
use nyanq_core::types::TrayStatus;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    ShowWindow,
    SetMode(String),
    ToggleSystemProxy(bool),
    ToggleTun(bool),
    Quit,
}

pub struct TrayController {
    tray: TrayIcon,
    id_show: MenuId,
    id_mode_rule: MenuId,
    id_mode_global: MenuId,
    id_mode_direct: MenuId,
    id_sys_proxy: MenuId,
    id_tun: MenuId,
    id_quit: MenuId,
    item_mode_rule: CheckMenuItem,
    item_mode_global: CheckMenuItem,
    item_mode_direct: CheckMenuItem,
    item_sys_proxy: CheckMenuItem,
    item_tun: CheckMenuItem,
    current_status: TrayStatus,
    current_tooltip: String,
}

impl TrayController {
    pub fn create(
        status: TrayStatus,
        mode: &str,
        sys_proxy: bool,
        tun: bool,
    ) -> Result<Self, String> {
        let menu = Menu::new();
        let item_show = MenuItem::new("打开 Nyan-Q", true, None);
        let item_mode_rule = CheckMenuItem::new("规则模式", true, mode == "rule", None);
        let item_mode_global = CheckMenuItem::new("全局模式", true, mode == "global", None);
        let item_mode_direct = CheckMenuItem::new("直连模式", true, mode == "direct", None);
        let mode_sub = Submenu::with_items(
            "代理模式",
            true,
            &[&item_mode_rule, &item_mode_global, &item_mode_direct],
        )
        .map_err(|e| format!("创建托盘代理模式子菜单失败：{e}"))?;

        let item_sys_proxy = CheckMenuItem::new("系统代理", true, sys_proxy, None);
        let item_tun = CheckMenuItem::new("TUN 模式", true, tun, None);
        let item_quit = MenuItem::new("退出 Nyan-Q", true, None);

        menu.append_items(&[
            &item_show,
            &PredefinedMenuItem::separator(),
            &mode_sub,
            &PredefinedMenuItem::separator(),
            &item_sys_proxy,
            &item_tun,
            &PredefinedMenuItem::separator(),
            &item_quit,
        ])
        .map_err(|e| format!("装配托盘菜单失败：{e}"))?;

        let icon = load_tray_icon(status)?;
        let tooltip = "Nyan-Q · 已断开".to_string();
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(&tooltip)
            .with_icon(icon)
            .build()
            .map_err(|e| format!("创建系统托盘图标失败：{e}"))?;

        Ok(Self {
            tray,
            id_show: item_show.id().clone(),
            id_mode_rule: item_mode_rule.id().clone(),
            id_mode_global: item_mode_global.id().clone(),
            id_mode_direct: item_mode_direct.id().clone(),
            id_sys_proxy: item_sys_proxy.id().clone(),
            id_tun: item_tun.id().clone(),
            id_quit: item_quit.id().clone(),
            item_mode_rule,
            item_mode_global,
            item_mode_direct,
            item_sys_proxy,
            item_tun,
            current_status: status,
            current_tooltip: tooltip,
        })
    }

    pub fn update_state(
        &mut self,
        status: TrayStatus,
        mode: &str,
        sys_proxy: bool,
        tun: bool,
        tooltip: &str,
    ) {
        if self.current_status != status
            && let Ok(icon) = load_tray_icon(status)
        {
            let _ = self.tray.set_icon(Some(icon));
            self.current_status = status;
        }
        if self.current_tooltip != tooltip {
            let _ = self.tray.set_tooltip(Some(tooltip));
            self.current_tooltip = tooltip.to_string();
        }
        self.item_mode_rule.set_checked(mode == "rule");
        self.item_mode_global.set_checked(mode == "global");
        self.item_mode_direct.set_checked(mode == "direct");
        self.item_sys_proxy.set_checked(sys_proxy);
        self.item_tun.set_checked(tun);
    }

    pub fn poll_actions(&self) -> Vec<TrayAction> {
        let mut actions = Vec::new();
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            match ev {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    ..
                }
                | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => {
                    actions.push(TrayAction::ShowWindow);
                }
                _ => {}
            }
        }
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            let id = ev.id();
            if *id == self.id_show {
                actions.push(TrayAction::ShowWindow);
            } else if *id == self.id_mode_rule {
                actions.push(TrayAction::SetMode("rule".to_string()));
            } else if *id == self.id_mode_global {
                actions.push(TrayAction::SetMode("global".to_string()));
            } else if *id == self.id_mode_direct {
                actions.push(TrayAction::SetMode("direct".to_string()));
            } else if *id == self.id_sys_proxy {
                actions.push(TrayAction::ToggleSystemProxy(self.item_sys_proxy.is_checked()));
            } else if *id == self.id_tun {
                actions.push(TrayAction::ToggleTun(self.item_tun.is_checked()));
            } else if *id == self.id_quit {
                actions.push(TrayAction::Quit);
            }
        }
        actions
    }
}

fn system_tray_icon_px() -> u32 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};
        let cx = unsafe { GetSystemMetrics(SM_CXSMICON) };
        if cx >= 16 {
            return cx as u32;
        }
    }
    32
}

fn load_tray_icon(status: TrayStatus) -> Result<Icon, String> {
    let size = system_tray_icon_px();
    let (rgba, w, h) = tray_icon_rgba(status, size)?;
    Icon::from_rgba(rgba, w, h).map_err(|e| format!("构造托盘图标失败：{e}"))
}
