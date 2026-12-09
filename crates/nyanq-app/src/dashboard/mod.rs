use crate::shell::NavPage;
use crate::state::AppState;
use crate::theme::{delay_semantic_color, nyan_palette};
use crate::ui::{
    PillTone, card_compact, card_header_icon, empty_state, hairline, m3_danger_icon_btn,
    m3_icon_badge, m3_icon_btn, m3_pill, m3_progress_bar, m3_segmented, page_header,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::chart::AreaChart;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    App, ClipboardItem, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, linear_color_stop,
    linear_gradient, prelude::FluentBuilder as _, px, rems,
};
use nyanq_core::formatters::{
    delay_tier, format_bytes, format_duration, format_expiry, format_percent, format_quota_bytes,
    format_rate, format_update_interval,
};
use nyanq_core::types::CoreState;

#[derive(Debug, Clone, Copy)]
pub enum DashboardEvent {
    Navigate(NavPage),
}

pub struct DashboardView {
    app: Entity<AppState>,
}

impl EventEmitter<DashboardEvent> for DashboardView {}

impl DashboardView {
    pub fn new(app: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |_, _, cx| cx.notify()).detach();
        Self { app }
    }
}

#[derive(Clone)]
struct TrafficPoint {
    label: SharedString,
    down_kbps: f64,
    up_kbps: f64,
}

#[derive(Clone)]
struct MemoryPoint {
    label: SharedString,
    app_mb: f64,
    core_mb: f64,
}

impl Render for DashboardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.app.read(cx);
        let p = nyan_palette(cx);

        let core_state = state.core_state;
        let connected_secs = state.connected_secs;
        let latest_traffic = state.latest_traffic;
        let latest_memory = state.latest_memory;
        let conn_snap = state.connections.clone();
        let exit_info = state.exit_info.clone();
        let site_latencies = state.site_latencies.clone();
        let lan_ip = state.lan_ip.clone();
        let mode = state.settings.mode.clone();
        let mixed_port = state.settings.mixed_port;
        let sys_proxy = state.settings.system_proxy_enabled;
        let tun = state.settings.tun_enabled;
        let allow_lan = state.settings.allow_lan;
        let active_profile = state.profiles.active_profile().cloned();

        let traffic_points: Vec<TrafficPoint> = if state.traffic_history.len() >= 2 {
            state
                .traffic_history
                .iter()
                .enumerate()
                .map(|(i, s)| TrafficPoint {
                    label: format!("-{}s", state.traffic_history.len().saturating_sub(i)).into(),
                    down_kbps: (s.down_bps as f64) / 1024.0,
                    up_kbps: (s.up_bps as f64) / 1024.0,
                })
                .collect()
        } else {
            vec![
                TrafficPoint {
                    label: "-1s".into(),
                    down_kbps: 0.0,
                    up_kbps: 0.0,
                },
                TrafficPoint {
                    label: "0s".into(),
                    down_kbps: (latest_traffic.down_bps as f64) / 1024.0,
                    up_kbps: (latest_traffic.up_bps as f64) / 1024.0,
                },
            ]
        };

        let memory_points: Vec<MemoryPoint> = if state.memory_history.len() >= 2 {
            state
                .memory_history
                .iter()
                .enumerate()
                .map(|(i, m)| MemoryPoint {
                    label: format!("#{}", i + 1).into(),
                    app_mb: (m.app_bytes as f64) / (1024.0 * 1024.0),
                    core_mb: (m.core_bytes.unwrap_or(0) as f64) / (1024.0 * 1024.0),
                })
                .collect()
        } else {
            vec![
                MemoryPoint {
                    label: "#1".into(),
                    app_mb: (latest_memory.app_bytes as f64) / (1024.0 * 1024.0),
                    core_mb: (latest_memory.core_bytes.unwrap_or(0) as f64) / (1024.0 * 1024.0),
                },
                MemoryPoint {
                    label: "#2".into(),
                    app_mb: (latest_memory.app_bytes as f64) / (1024.0 * 1024.0),
                    core_mb: (latest_memory.core_bytes.unwrap_or(0) as f64) / (1024.0 * 1024.0),
                },
            ]
        };

        // Qt TrafficChart uses chartDownload (blue) and chartUpload (amber) for both charts;
        // draw upload/core underneath download/app so the primary series remains crisp on top.
        let down_color = p.chart_download;
        let up_color = p.chart_upload;

        // ---- Row 1: Traffic (7) + Memory (4), equal height ~238px ----
        let traffic_chart = AreaChart::new(traffic_points)
            .id("dashboard-traffic-chart")
            .x(|d| d.label.clone())
            .y(|d| d.up_kbps)
            .stroke(up_color)
            .fill(linear_gradient(
                180.,
                linear_color_stop(up_color.opacity(0.24), 0.),
                linear_color_stop(up_color.opacity(0.0), 1.),
            ))
            .natural()
            .name("上传")
            .y(|d| d.down_kbps)
            .stroke(down_color)
            .fill(linear_gradient(
                180.,
                linear_color_stop(down_color.opacity(0.28), 0.),
                linear_color_stop(down_color.opacity(0.0), 1.),
            ))
            .natural()
            .name("下载")
            .tooltip_value(|_, _, v| format_rate((v * 1024.0) as u64).into())
            .x_axis(false)
            .grid(true)
            .appear(false);

        let traffic_card = card_compact(cx)
            .w_full()
            .h(rems(15.25))
            .px_5()
            .py_3()
            .gap_1p5()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(rems(0.9375))
                            .font_semibold()
                            .text_color(p.on_surface)
                            .child("实时流量"),
                    )
                    .child(m3_pill("最近 60 秒", PillTone::Neutral, false, cx)),
            )
            .child(
                // Prominent 22px metric row matching Qt DashboardPage
                h_flex()
                    .items_baseline()
                    .gap_6()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Icon::new(IconName::ArrowDown)
                                    .size(rems(0.95))
                                    .text_color(down_color),
                            )
                            .child(
                                div()
                                    .text_size(rems(1.375))
                                    .font_semibold()
                                    .text_color(p.on_surface)
                                    .child(format_rate(latest_traffic.down_bps)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.on_surface_variant)
                                    .child("下载"),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Icon::new(IconName::ArrowUp)
                                    .size(rems(0.95))
                                    .text_color(up_color),
                            )
                            .child(
                                div()
                                    .text_size(rems(1.375))
                                    .font_semibold()
                                    .text_color(p.on_surface)
                                    .child(format_rate(latest_traffic.up_bps)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.on_surface_variant)
                                    .child("上传"),
                            ),
                    ),
            )
            .child(div().w_full().flex_1().min_h_0().child(traffic_chart))
            .child(hairline(cx))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .pt_0p5()
                    .child(
                        h_flex()
                            .items_baseline()
                            .gap_3()
                            .child(
                                div()
                                    .text_size(rems(0.6875))
                                    .text_color(p.on_surface_variant)
                                    .child("本次会话"),
                            )
                            .child(
                                div()
                                    .text_size(rems(0.8125))
                                    .font_semibold()
                                    .text_color(p.on_surface)
                                    .child(format!(
                                        "↓ {}   ↑ {}",
                                        format_bytes(conn_snap.download_total),
                                        format_bytes(conn_snap.upload_total)
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_size(rems(0.6875))
                            .text_color(p.on_surface_variant)
                            .child(if core_state == CoreState::Running {
                                format_duration(connected_secs)
                            } else {
                                core_state.label_zh().to_string()
                            }),
                    ),
            );

        let memory_chart = AreaChart::new(memory_points)
            .id("dashboard-memory-chart")
            .x(|d| d.label.clone())
            .y(|d| d.core_mb)
            .stroke(up_color)
            .fill(linear_gradient(
                180.,
                linear_color_stop(up_color.opacity(0.24), 0.),
                linear_color_stop(up_color.opacity(0.0), 1.),
            ))
            .natural()
            .name("内核")
            .y(|d| d.app_mb)
            .stroke(down_color)
            .fill(linear_gradient(
                180.,
                linear_color_stop(down_color.opacity(0.28), 0.),
                linear_color_stop(down_color.opacity(0.0), 1.),
            ))
            .natural()
            .name("应用")
            .tooltip_value(|_, _, v| format!("{v:.1} MB").into())
            .x_axis(false)
            .grid(true)
            .appear(false);

        let memory_card = card_compact(cx)
            .w_full()
            .h(rems(15.25))
            .px_4()
            .py_3()
            .gap_1p5()
            .child(card_header_icon(IconName::Cpu, "内存信息", None, cx))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_6()
                    .pt_0p5()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .w(px(7.))
                                            .h(px(7.))
                                            .rounded_full()
                                            .bg(down_color),
                                    )
                                    .child(
                                        div()
                                            .text_size(rems(0.6875))
                                            .text_color(p.on_surface_variant)
                                            .child("应用"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(p.on_surface)
                                    .child(format_bytes(latest_memory.app_bytes)),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .w(px(7.))
                                            .h(px(7.))
                                            .rounded_full()
                                            .bg(up_color),
                                    )
                                    .child(
                                        div()
                                            .text_size(rems(0.6875))
                                            .text_color(p.on_surface_variant)
                                            .child("内核"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(p.on_surface)
                                    .child(
                                        latest_memory
                                            .core_bytes
                                            .map(format_bytes)
                                            .unwrap_or_else(|| "未运行".to_string()),
                                    ),
                            ),
                    ),
            )
            .child(div().w_full().flex_1().min_h_0().child(memory_chart));

        // ---- Row 2: (Exit + Mode) | (LAN + Toggles) | (Site Latency) ----
        let app_for_exit = self.app.clone();
        let exit_status_pill = if exit_info.probing {
            m3_pill("探测中", PillTone::Warning, true, cx)
        } else if exit_info.valid {
            let label = if !exit_info.country_code.is_empty() && !exit_info.country.is_empty() {
                format!("{} · {}", exit_info.country_code, exit_info.country)
            } else if !exit_info.country.is_empty() {
                exit_info.country.clone()
            } else {
                "已连接".to_string()
            };
            m3_pill(label, PillTone::Info, false, cx)
        } else if !exit_info.error.is_empty() {
            m3_pill("不可用", PillTone::Danger, false, cx)
        } else {
            m3_pill("未连接", PillTone::Neutral, false, cx)
        };

        let exit_card = card_compact(cx)
            .flex_1()
            .min_h(rems(8.125))
            .px_4()
            .py_3()
            .justify_between()
            .child(card_header_icon(
                IconName::Globe,
                "网络出口",
                Some(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(exit_status_pill)
                        .child(
                            m3_icon_btn("dash-refresh-exit", IconName::RefreshCw, "刷新出口信息")
                                .small()
                                .loading(exit_info.probing)
                                .on_click(move |_, _, cx| {
                                    app_for_exit.update(cx, |s, cx| s.refresh_exit_ip(cx));
                                }),
                        )
                        .into_any_element(),
                ),
                cx,
            ))
            .child(if exit_info.valid {
                let loc = [exit_info.region.as_str(), exit_info.city.as_str()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_size(rems(1.4375))
                            .font_semibold()
                            .text_color(p.on_surface)
                            .truncate()
                            .child(exit_info.ip.clone()),
                    )
                    .when(!loc.is_empty(), |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(p.on_surface_variant)
                                .truncate()
                                .child(loc),
                        )
                    })
                    .when(!exit_info.organization.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(rems(0.6875))
                                .text_color(p.on_surface_variant)
                                .truncate()
                                .child(exit_info.organization.clone()),
                        )
                    })
            } else {
                v_flex().gap_1().child(
                    div()
                        .text_size(rems(0.8125))
                        .text_color(p.on_surface_variant)
                        .child(if exit_info.probing {
                            "正在检测出口 IP…".to_string()
                        } else if !exit_info.error.is_empty() {
                            exit_info.error.clone()
                        } else {
                            "内核运行后自动探测出口地址".to_string()
                        }),
                )
            });

        let mode_ix = match mode.as_str() {
            "global" => 1,
            "direct" => 2,
            _ => 0,
        };
        let app_for_mode = self.app.clone();
        // Qt modeCard: fixed 62px height, single horizontal row
        let mode_card = h_flex()
            .w_full()
            .h(rems(3.875))
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .rounded(cx.theme().radius_lg)
            .bg(p.surface_container)
            .border_1()
            .border_color(p.outline_variant)
            .child(
                div()
                    .text_size(rems(0.9375))
                    .font_semibold()
                    .text_color(p.on_surface)
                    .child("代理模式"),
            )
            .child(
                div().w(rems(11.5)).child(m3_segmented(
                    "dash-mode-tabs",
                    &["规则", "全局", "直连"],
                    mode_ix,
                    false,
                    move |ix, _, cx| {
                        let target = match ix {
                            1 => "global",
                            2 => "direct",
                            _ => "rule",
                        };
                        app_for_mode.update(cx, |s, cx| s.set_mode(target, cx));
                    },
                    cx,
                )),
            );

        let row2_left = v_flex()
            .flex_1()
            .flex_basis(px(0.))
            .min_w_0()
            .gap_2()
            .child(exit_card)
            .child(mode_card);

        let lan_copy = lan_ip.clone();
        let app_notify_copy = self.app.clone();
        let app_sys = self.app.clone();
        let app_tun = self.app.clone();
        let app_lan = self.app.clone();

        let sys_desc = if sys_proxy {
            format!("已启用 · 通过 127.0.0.1:{mixed_port} 转发")
        } else {
            format!("通过 127.0.0.1:{mixed_port} 转发")
        };
        let tun_desc = if tun {
            "已启用 · 虚拟网卡全局接管".to_string()
        } else {
            "虚拟网卡全局接管（按需通过 Helper 提权）".to_string()
        };
        let lan_desc = if allow_lan {
            format!("已开放 · 局域网可访问 :{mixed_port}")
        } else {
            "允许局域网内其他设备共享混合端口".to_string()
        };

        let controls_card = card_compact(cx)
            .flex_1()
            .flex_basis(px(0.))
            .min_h(rems(12.5))
            .px_4()
            .py_3()
            .gap_2()
            .justify_between()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(m3_icon_badge(IconName::Network, 1.5, 0.9, 8.0, cx))
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(rems(0.6875))
                                            .text_color(p.on_surface_variant)
                                            .child("本机内网 IP"),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(p.on_surface)
                                            .truncate()
                                            .child(lan_ip),
                                    ),
                            ),
                    )
                    .child(
                        m3_icon_btn("dash-copy-lan", IconName::Copy, "复制内网 IP")
                            .small()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(lan_copy.clone()));
                                app_notify_copy.update(cx, |s, cx| {
                                    s.emit_notify(
                                        nyanq_core::types::LogLevel::Info,
                                        format!("已复制内网 IP：{lan_copy}"),
                                        cx,
                                    );
                                });
                            }),
                    ),
            )
            .child(hairline(cx))
            .child(
                v_flex()
                    .gap_2()
                    .child(toggle_row(
                        "dash-toggle-sysproxy",
                        IconName::Globe,
                        "系统代理",
                        &sys_desc,
                        sys_proxy,
                        move |checked, _, cx| {
                            app_sys.update(cx, |s, cx| s.set_system_proxy(*checked, cx));
                        },
                        cx,
                    ))
                    .child(toggle_row(
                        "dash-toggle-tun",
                        IconName::Shield,
                        "TUN 模式",
                        &tun_desc,
                        tun,
                        move |checked, _, cx| {
                            app_tun.update(cx, |s, cx| s.set_tun_enabled(*checked, cx));
                        },
                        cx,
                    ))
                    .child(toggle_row(
                        "dash-toggle-lan",
                        IconName::Wifi,
                        "局域网代理",
                        &lan_desc,
                        allow_lan,
                        move |checked, _, cx| {
                            app_lan.update(cx, |s, cx| s.set_allow_lan(*checked, cx));
                        },
                        cx,
                    )),
            );

        let app_for_sites = self.app.clone();
        let any_site_probing = site_latencies.iter().any(|s| s.probing);
        let sites_card = card_compact(cx)
            .flex_1()
            .flex_basis(px(0.))
            .min_h(rems(12.5))
            .px_4()
            .py_3()
            .gap_2()
            .justify_between()
            .child(card_header_icon(
                IconName::Activity,
                "服务状态",
                Some(
                    m3_icon_btn("dash-refresh-sites", IconName::RefreshCw, "重新检测服务延迟")
                        .small()
                        .loading(any_site_probing)
                        .on_click(move |_, _, cx| {
                            app_for_sites.update(cx, |s, cx| s.refresh_site_latencies(cx));
                        })
                        .into_any_element(),
                ),
                cx,
            ))
            .child(
                v_flex().gap_1p5().children(site_latencies.into_iter().map(|site| {
                    let (label, color) = if site.probing {
                        ("测试中".to_string(), p.warning)
                    } else if site.ok && site.delay_ms > 0 {
                        let tier = delay_tier(site.delay_ms);
                        (
                            format!("{} ms", site.delay_ms),
                            delay_semantic_color(tier, cx.theme()),
                        )
                    } else if site.updated_at.is_some() {
                        ("超时".to_string(), p.error)
                    } else {
                        ("未连接".to_string(), p.on_surface_variant)
                    };
                    let code = site.short_code.clone();
                    // Qt SiteLatencyTile: 38px height, 9px radius, surfaceContainerHigh + 1px hairline + 20x20 letter badge
                    h_flex()
                        .w_full()
                        .h(px(38.))
                        .items_center()
                        .justify_between()
                        .px_2()
                        .rounded(px(9.))
                        .bg(p.surface_container_high)
                        .border_1()
                        .border_color(p.outline_variant.opacity(0.45))
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    div()
                                        .w(px(22.))
                                        .h(px(22.))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(6.))
                                        .bg(p.primary.opacity(0.12))
                                        .text_size(rems(0.625))
                                        .font_bold()
                                        .text_color(p.primary)
                                        .child(code),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_semibold()
                                        .text_color(p.on_surface)
                                        .truncate()
                                        .child(site.name),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(rems(0.6875))
                                .font_semibold()
                                .text_color(color)
                                .child(label),
                        )
                })),
            )
            .child(
                div()
                    .text_size(rems(0.6875))
                    .text_color(p.on_surface_variant)
                    .child("每 60 秒自动检测"),
            );

        // ---- Row 3: Active Connections (7) + Active Profile (4), equal height ~244px ----
        let conn_count = conn_snap.connections.len();
        let conns_list = conn_snap.connections;
        let app_close_conn = self.app.clone();

        let connections_card = card_compact(cx)
            .w_full()
            .h(rems(15.25))
            .px_5()
            .py_3()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(m3_icon_badge(IconName::Network, 1.5, 0.9, 8.0, cx))
                            .child(
                                div()
                                    .text_size(rems(0.9375))
                                    .font_semibold()
                                    .text_color(p.on_surface)
                                    .child("活动连接"),
                            )
                            .child(m3_pill(
                                format!("{conn_count}"),
                                if conn_count > 0 {
                                    PillTone::Success
                                } else {
                                    PillTone::Neutral
                                },
                                false,
                                cx,
                            )),
                    )
                    .child(
                        m3_icon_btn("dash-goto-connections", IconName::ArrowRight, "查看全部活动连接")
                            .small()
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(DashboardEvent::Navigate(NavPage::Connections));
                            })),
                    ),
            )
            .child(hairline(cx))
            .child(if conns_list.is_empty() {
                div().flex_1().flex().items_center().justify_center().child(
                    empty_state(
                        IconName::Network,
                        "暂无活动连接",
                        "内核运行且产生代理流量后将在此展示实时连接",
                        None,
                        cx,
                    )
                    .py_2(),
                )
                .into_any_element()
            } else {
                v_flex()
                    .id("dash-connections-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .children(conns_list.into_iter().take(40).enumerate().map(|(ix, c)| {
                        let cid = c.id.clone();
                        let app_c = app_close_conn.clone();
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .px_2p5()
                            .py_2()
                            .rounded(px(10.))
                            .hover(move |s| s.bg(p.surface_container_high))
                            .when(ix > 0, |el| {
                                el.border_t_1().border_color(p.outline_variant.opacity(0.45))
                            })
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_size(rems(0.8125))
                                            .font_semibold()
                                            .text_color(p.on_surface)
                                            .truncate()
                                            .child(c.host),
                                    )
                                    .child(
                                        div()
                                            .text_size(rems(0.6875))
                                            .text_color(p.on_surface_variant)
                                            .truncate()
                                            .child(format!(
                                                "{} · {}",
                                                if c.rule.is_empty() { "MATCH" } else { &c.rule },
                                                c.chain
                                            )),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_2p5()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_2()
                                            .text_size(rems(0.6875))
                                            .font_semibold()
                                            .child(
                                                div()
                                                    .text_color(down_color)
                                                    .child(format!("↓ {}", format_bytes(c.download))),
                                            )
                                            .child(
                                                div()
                                                    .text_color(up_color)
                                                    .child(format!("↑ {}", format_bytes(c.upload))),
                                            ),
                                    )
                                    .child(
                                        m3_danger_icon_btn(
                                            SharedString::from(format!("dash-close-conn-{cid}")),
                                            IconName::X,
                                            "断开连接",
                                            cx,
                                        )
                                        .xsmall()
                                        .on_click(move |_, _, cx| {
                                            app_c.update(cx, |s, cx| {
                                                s.close_connection(cid.clone(), cx)
                                            });
                                        }),
                                    ),
                            )
                    }))
                    .into_any_element()
            });

        let profile_card = card_compact(cx)
            .w_full()
            .h(rems(15.25))
            .px_4()
            .py_3()
            .gap_2()
            .justify_between()
            .child(card_header_icon(
                IconName::Layers,
                "配置",
                Some(
                    m3_icon_btn("dash-goto-profiles", IconName::ArrowRight, "管理订阅配置")
                        .small()
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(DashboardEvent::Navigate(NavPage::Profiles));
                        }))
                        .into_any_element(),
                ),
                cx,
            ))
            .child(if let Some(pr) = active_profile {
                let is_remote = pr.is_remote();
                let used = pr.used_bytes();
                let pct = if pr.total > 0 {
                    ((used as f64 / pr.total as f64) * 100.0).clamp(0.0, 100.0) as f32
                } else {
                    0.0
                };
                v_flex()
                    .flex_1()
                    .justify_between()
                    .gap_2()
                    .child(
                        v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(rems(1.125))
                                            .font_semibold()
                                            .text_color(p.on_surface)
                                            .truncate()
                                            .child(pr.name.clone()),
                                    )
                                    .child(m3_pill(
                                        if is_remote { "订阅" } else { "本地" },
                                        if is_remote {
                                            PillTone::Info
                                        } else {
                                            PillTone::Neutral
                                        },
                                        false,
                                        cx,
                                    )),
                            )
                            .child(
                                v_flex()
                                    .gap_1()
                                    .when(is_remote && pr.expire_at > 0, |el| {
                                        el.child(profile_meta_row(
                                            "到期",
                                            format_expiry(pr.expire_at),
                                            cx,
                                        ))
                                    })
                                    .when(is_remote, |el| {
                                        el.child(profile_meta_row(
                                            "自动更新",
                                            format_update_interval(pr.update_interval_hours),
                                            cx,
                                        ))
                                    })
                                    .child(profile_meta_row("配置文件", pr.file_name.clone(), cx)),
                            ),
                    )
                    .when(pr.has_traffic_info(), |el| {
                        el.child(
                            v_flex()
                                .gap_1()
                                .child(
                                    h_flex()
                                        .w_full()
                                        .justify_between()
                                        .text_size(rems(0.6875))
                                        .child(
                                            div().text_color(p.on_surface).child(format!(
                                                "{} / {}",
                                                format_quota_bytes(used),
                                                format_quota_bytes(pr.total)
                                            )),
                                        )
                                        .child(
                                            div()
                                                .text_color(p.on_surface_variant)
                                                .child(format_percent(used, pr.total)),
                                        ),
                                )
                                .child(m3_progress_bar(pct, 4.5, cx)),
                        )
                    })
                    .child(
                        div()
                            .text_size(rems(0.6875))
                            .text_color(p.on_surface_variant)
                            .child("点击右上角进入配置管理"),
                    )
            } else {
                div().flex_1().flex().items_center().justify_center().child(
                    empty_state(
                        IconName::Layers,
                        "未选择配置",
                        "前往配置页导入订阅或本地 YAML",
                        None,
                        cx,
                    )
                    .py_2(),
                )
            });

        // 7:4 row helper via flex_grow ratio: wrap left with w(relative(7/11)) or nested flex ratio
        let row1 = h_flex()
            .w_full()
            .gap_4()
            .items_stretch()
            .child(div().flex_1().min_w_0().w(gpui_kit::relative(0.636)).child(traffic_card))
            .child(div().w(gpui_kit::relative(0.364)).min_w(rems(18.0)).child(memory_card));

        let row2 = h_flex()
            .w_full()
            .gap_4()
            .items_stretch()
            .child(row2_left)
            .child(controls_card)
            .child(sites_card);

        let row3 = h_flex()
            .w_full()
            .gap_4()
            .items_stretch()
            .child(div().flex_1().min_w_0().w(gpui_kit::relative(0.636)).child(connections_card))
            .child(div().w(gpui_kit::relative(0.364)).min_w(rems(18.0)).child(profile_card));

        v_flex()
            .id("dashboard-page-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .px_8()
            .pt_3()
            .pb_3()
            .gap_2p5()
            .child(page_header("仪表盘", "", [], cx))
            .child(row1)
            .child(row2)
            .child(row3)
    }
}

fn profile_meta_row(label: &'static str, value: String, cx: &App) -> impl IntoElement {
    let p = nyan_palette(cx);
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .text_xs()
        .child(div().flex_shrink_0().text_color(p.on_surface_variant).child(label))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_right()
                .text_color(p.on_surface)
                .truncate()
                .child(value),
        )
}

fn toggle_row(
    id: &'static str,
    icon: IconName,
    title: &'static str,
    description: &str,
    checked: bool,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let p = nyan_palette(cx);
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2p5()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2p5()
                .child(m3_icon_badge(icon, 2.0, 1.05, 9.0, cx))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(rems(0.8125))
                                .font_semibold()
                                .text_color(p.on_surface)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(rems(0.6875))
                                .text_color(p.on_surface_variant)
                                .truncate()
                                .child(description.to_string()),
                        ),
                ),
        )
        .child(
            Switch::new(id)
                .checked(checked)
                .on_change(on_change),
        )
}
