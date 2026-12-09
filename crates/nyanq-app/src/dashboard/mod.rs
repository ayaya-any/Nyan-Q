use crate::shell::NavPage;
use crate::state::AppState;
use crate::theme::delay_semantic_color;
use crate::ui::{card, card_header, empty_state, hairline, page_header, status_dot};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::chart::AreaChart;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    App, ClipboardItem, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, linear_color_stop,
    linear_gradient, prelude::FluentBuilder as _, rems,
};
use nyanq_core::formatters::{
    DelayTier, delay_tier, format_bytes, format_duration, format_expiry, format_percent,
    format_quota_bytes, format_rate, format_relative_time, format_update_interval,
    url_host_display,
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
        let theme = cx.theme();

        let core_state = state.core_state;
        let connected_secs = state.connected_secs;
        let latest_traffic = state.latest_traffic;
        let latest_memory = state.latest_memory;
        let conn_snap = state.connections.clone();
        let exit_info = state.exit_info.clone();
        let site_latencies = state.site_latencies.clone();
        let lan_ip = state.lan_ip.clone();
        let mode = state.settings.mode.clone();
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

        let down_color = theme.chart_1;
        let up_color = theme.chart_2;
        let mem_app_color = theme.primary;
        let mem_core_color = theme.success;

        // ---- Row 1: Traffic (7) + Memory (4) ----
        let traffic_chart = AreaChart::new(traffic_points)
            .id("dashboard-traffic-chart")
            .x(|d| d.label.clone())
            .y(|d| d.down_kbps)
            .stroke(down_color)
            .fill(linear_gradient(
                180.,
                linear_color_stop(down_color.opacity(0.32), 0.),
                linear_color_stop(down_color.opacity(0.02), 1.),
            ))
            .natural()
            .name("下载")
            .y(|d| d.up_kbps)
            .stroke(up_color)
            .fill(linear_gradient(
                180.,
                linear_color_stop(up_color.opacity(0.26), 0.),
                linear_color_stop(up_color.opacity(0.02), 1.),
            ))
            .natural()
            .name("上传")
            .tooltip_value(|_, _, v| format_rate((v * 1024.0) as u64).into())
            .x_axis(false)
            .grid(true)
            .appear(false);

        let traffic_card = card(cx)
            .flex_1()
            .flex_basis(rems(28.0))
            .child(card_header(
                "实时流量",
                Some(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .child(status_dot(down_color))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("下载"),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(theme.foreground)
                                        .child(format_rate(latest_traffic.down_bps)),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .child(status_dot(up_color))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("上传"),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(theme.foreground)
                                        .child(format_rate(latest_traffic.up_bps)),
                                ),
                        )
                        .into_any_element(),
                ),
                cx,
            ))
            .child(div().w_full().h(rems(9.5)).child(traffic_chart))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .pt_1()
                    .child(
                        h_flex()
                            .gap_4()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("本次下载 {}", format_bytes(conn_snap.download_total)))
                            .child(format!("本次上传 {}", format_bytes(conn_snap.upload_total))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(if core_state == CoreState::Running {
                                format!("已连接 {}", format_duration(connected_secs))
                            } else {
                                core_state.label_zh().to_string()
                            }),
                    ),
            );

        let memory_chart = AreaChart::new(memory_points)
            .id("dashboard-memory-chart")
            .x(|d| d.label.clone())
            .y(|d| d.app_mb)
            .stroke(mem_app_color)
            .fill(linear_gradient(
                180.,
                linear_color_stop(mem_app_color.opacity(0.28), 0.),
                linear_color_stop(mem_app_color.opacity(0.02), 1.),
            ))
            .natural()
            .name("应用")
            .y(|d| d.core_mb)
            .stroke(mem_core_color)
            .fill(linear_gradient(
                180.,
                linear_color_stop(mem_core_color.opacity(0.24), 0.),
                linear_color_stop(mem_core_color.opacity(0.02), 1.),
            ))
            .natural()
            .name("内核")
            .tooltip_value(|_, _, v| format!("{v:.1} MB").into())
            .x_axis(false)
            .grid(true)
            .appear(false);

        let memory_card = card(cx)
            .w(rems(21.0))
            .flex_shrink_0()
            .child(card_header("内存信息", None, cx))
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .gap_2()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(status_dot(mem_app_color))
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("应用")),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(format_bytes(latest_memory.app_bytes)),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_0p5()
                            .items_end()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(status_dot(mem_core_color))
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("内核")),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(
                                        latest_memory
                                            .core_bytes
                                            .map(format_bytes)
                                            .unwrap_or_else(|| "未运行".to_string()),
                                    ),
                            ),
                    ),
            )
            .child(div().w_full().h(rems(8.0)).child(memory_chart));

        // ---- Row 2: (Exit + Mode) | (LAN + Toggles) | (Site Latency) ----
        let app_for_exit = self.app.clone();
        let exit_card = card(cx)
            .flex_1()
            .child(card_header(
                "网络出口",
                Some(
                    Button::new("dash-refresh-exit")
                        .ghost()
                        .xsmall()
                        .icon(IconName::RefreshCw)
                        .loading(exit_info.probing)
                        .tooltip("刷新出口信息")
                        .on_click(move |_, _, cx| {
                            app_for_exit.update(cx, |s, cx| s.refresh_exit_ip(cx));
                        })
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
                    .gap_1p5()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_base()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(exit_info.ip.clone()),
                            )
                            .when(!exit_info.country.is_empty(), |el| {
                                el.child(Tag::info().small().child(exit_info.country.clone()))
                            }),
                    )
                    .when(!loc.is_empty(), |el| {
                        el.child(div().text_xs().text_color(theme.muted_foreground).child(loc))
                    })
                    .when(!exit_info.organization.is_empty(), |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .truncate()
                                .child(exit_info.organization.clone()),
                        )
                    })
            } else {
                v_flex().gap_1().child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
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
        let mode_card = card(cx)
            .child(card_header("代理模式", None, cx))
            .child(
                TabBar::new("dash-mode-tabs")
                    .segmented()
                    .selected_index(mode_ix)
                    .on_click(move |ix, _, cx| {
                        let target = match *ix {
                            1 => "global",
                            2 => "direct",
                            _ => "rule",
                        };
                        app_for_mode.update(cx, |s, cx| s.set_mode(target, cx));
                    })
                    .child(Tab::new().label("规则"))
                    .child(Tab::new().label("全局"))
                    .child(Tab::new().label("直连")),
            );

        let row2_left = v_flex().flex_1().min_w_0().gap_4().child(exit_card).child(mode_card);

        let lan_copy = lan_ip.clone();
        let app_notify_copy = self.app.clone();
        let app_sys = self.app.clone();
        let app_tun = self.app.clone();
        let app_lan = self.app.clone();
        let controls_card = card(cx)
            .flex_1()
            .justify_between()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("本机内网 IP"))
                            .child(
                                div()
                                    .text_base()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(lan_ip),
                            ),
                    )
                    .child(
                        Button::new("dash-copy-lan")
                            .ghost()
                            .small()
                            .icon(IconName::Copy)
                            .tooltip("复制内网 IP")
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
                    .gap_3()
                    .child(toggle_row(
                        "dash-toggle-sysproxy",
                        "系统代理",
                        "接管 Windows 浏览器与系统代理",
                        sys_proxy,
                        move |checked, _, cx| {
                            app_sys.update(cx, |s, cx| s.set_system_proxy(*checked, cx));
                        },
                        cx,
                    ))
                    .child(toggle_row(
                        "dash-toggle-tun",
                        "TUN 模式",
                        "虚拟网卡全局接管（按需通过 Helper 提权）",
                        tun,
                        move |checked, _, cx| {
                            app_tun.update(cx, |s, cx| s.set_tun_enabled(*checked, cx));
                        },
                        cx,
                    ))
                    .child(toggle_row(
                        "dash-toggle-lan",
                        "局域网代理",
                        "允许局域网内其他设备共享混合端口",
                        allow_lan,
                        move |checked, _, cx| {
                            app_lan.update(cx, |s, cx| s.set_allow_lan(*checked, cx));
                        },
                        cx,
                    )),
            );

        let app_for_sites = self.app.clone();
        let any_site_probing = site_latencies.iter().any(|s| s.probing);
        let sites_card = card(cx)
            .flex_1()
            .justify_between()
            .child(card_header(
                "服务状态",
                Some(
                    Button::new("dash-refresh-sites")
                        .ghost()
                        .xsmall()
                        .icon(IconName::RefreshCw)
                        .loading(any_site_probing)
                        .tooltip("重新检测服务延迟")
                        .on_click(move |_, _, cx| {
                            app_for_sites.update(cx, |s, cx| s.refresh_site_latencies(cx));
                        })
                        .into_any_element(),
                ),
                cx,
            ))
            .child(
                v_flex().gap_2p5().children(site_latencies.into_iter().map(|site| {
                    let (label, tier) = if site.probing {
                        ("检测中…".to_string(), DelayTier::Untested)
                    } else if site.ok && site.delay_ms > 0 {
                        (format!("{} ms", site.delay_ms), delay_tier(site.delay_ms))
                    } else if site.updated_at.is_some() {
                        ("超时".to_string(), DelayTier::Timeout)
                    } else {
                        ("待测".to_string(), DelayTier::Untested)
                    };
                    let color = delay_semantic_color(tier, cx.theme());
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .py_1()
                        .px_2p5()
                        .rounded(cx.theme().radius)
                        .bg(cx.theme().muted.opacity(0.45))
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(status_dot(color))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_medium()
                                        .text_color(cx.theme().foreground)
                                        .child(site.name),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(color)
                                .child(label),
                        )
                })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("每 60 秒自动检测"),
            );

        // ---- Row 3: Active Connections (7) + Active Profile (4) ----
        let conn_count = conn_snap.connections.len();
        let top_conns = conn_snap.connections.into_iter().take(6).collect::<Vec<_>>();
        let app_close_conn = self.app.clone();

        let connections_card = card(cx)
            .flex_1()
            .flex_basis(rems(28.0))
            .child(card_header(
                "活动连接",
                Some(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(Tag::secondary().small().child(format!("{conn_count} 条")))
                        .child(
                            Button::new("dash-goto-connections")
                                .ghost()
                                .xsmall()
                                .label("查看全部")
                                .icon(IconName::ArrowRight)
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(DashboardEvent::Navigate(NavPage::Connections));
                                })),
                        )
                        .into_any_element(),
                ),
                cx,
            ))
            .child(if top_conns.is_empty() {
                div()
                    .py_6()
                    .child(empty_state(
                        IconName::Network,
                        "暂无活动连接",
                        "内核运行且产生代理流量后将在此展示实时连接",
                        None,
                    ))
            } else {
                v_flex().gap_1p5().children(top_conns.into_iter().map(|c| {
                    let cid = c.id.clone();
                    let app_c = app_close_conn.clone();
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(cx.theme().radius)
                        .bg(cx.theme().muted.opacity(0.35))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_medium()
                                        .text_color(cx.theme().foreground)
                                        .truncate()
                                        .child(c.host),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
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
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "↓ {}  ↑ {}",
                                            format_bytes(c.download),
                                            format_bytes(c.upload)
                                        )),
                                )
                                .child(
                                    Button::new(SharedString::from(format!("dash-close-conn-{cid}")))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::X)
                                        .tooltip("断开连接")
                                        .on_click(move |_, _, cx| {
                                            app_c.update(cx, |s, cx| {
                                                s.close_connection(cid.clone(), cx)
                                            });
                                        }),
                                ),
                        )
                }))
            });

        let profile_card = card(cx)
            .w(rems(21.0))
            .flex_shrink_0()
            .justify_between()
            .child(card_header(
                "配置",
                Some(
                    Button::new("dash-goto-profiles")
                        .ghost()
                        .xsmall()
                        .label("管理")
                        .icon(IconName::ArrowRight)
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(DashboardEvent::Navigate(NavPage::Profiles));
                        }))
                        .into_any_element(),
                ),
                cx,
            ))
            .child(if let Some(p) = active_profile {
                let kind_label = if p.is_remote() { "远程订阅" } else { "本地配置" };
                let source = if p.is_remote() {
                    url_host_display(&p.url)
                } else {
                    p.file_name.clone()
                };
                let used = p.used_bytes();
                let pct = if p.total > 0 {
                    ((used as f64 / p.total as f64) * 100.0).clamp(0.0, 100.0) as f32
                } else {
                    0.0
                };
                v_flex()
                    .gap_2p5()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_base()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .truncate()
                                    .child(p.name.clone()),
                            )
                            .child(Tag::info().small().child(kind_label)),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("来源：{source}"))
                            .when(p.is_remote(), |el| {
                                el.child(format!(
                                    "自动更新：{}",
                                    format_update_interval(p.update_interval_hours)
                                ))
                            })
                            .when(p.expire_at > 0, |el| {
                                el.child(format!("到期时间：{}", format_expiry(p.expire_at)))
                            })
                            .child(format!("最近更新：{}", format_relative_time(p.updated_at))),
                    )
                    .when(p.has_traffic_info(), |el| {
                        el.child(
                            v_flex()
                                .gap_1p5()
                                .pt_1()
                                .child(
                                    h_flex()
                                        .w_full()
                                        .justify_between()
                                        .text_xs()
                                        .child(
                                            div()
                                                .text_color(theme.foreground)
                                                .child(format!(
                                                    "{} / {}",
                                                    format_quota_bytes(used),
                                                    format_quota_bytes(p.total)
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_color(theme.muted_foreground)
                                                .child(format_percent(used, p.total)),
                                        ),
                                )
                                .child(
                                    Progress::new("dash-profile-quota")
                                        .value(pct)
                                        .xsmall(),
                                ),
                        )
                    })
            } else {
                div().py_4().child(empty_state(
                    IconName::Layers,
                    "未选择配置",
                    "前往配置页导入订阅或本地 YAML",
                    None,
                ))
            });

        let subtitle = match core_state {
            CoreState::Running => format!(
                "Mihomo {} · 已持续运行 {}",
                if state.core_version.is_empty() {
                    "已就绪"
                } else {
                    &state.core_version
                },
                format_duration(connected_secs)
            ),
            _ => format!("内核状态：{}", core_state.label_zh()),
        };

        v_flex()
            .id("dashboard-page-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .p_6()
            .gap_4()
            .child(page_header("仪表盘", subtitle, [], cx))
            .child(
                h_flex()
                    .w_full()
                    .items_stretch()
                    .gap_4()
                    .child(traffic_card)
                    .child(memory_card),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_stretch()
                    .gap_4()
                    .child(row2_left)
                    .child(controls_card)
                    .child(sites_card),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_stretch()
                    .gap_4()
                    .child(connections_card)
                    .child(profile_card),
            )
    }
}

fn toggle_row(
    id: &'static str,
    title: &'static str,
    desc: &'static str,
    checked: bool,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_medium()
                        .text_color(cx.theme().foreground)
                        .child(title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .truncate()
                        .child(desc),
                ),
        )
        .child(Switch::new(id).checked(checked).on_change(on_change))
}
