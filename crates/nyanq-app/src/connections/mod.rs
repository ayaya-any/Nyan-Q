use crate::state::AppState;
use crate::theme::nyan_palette;
use crate::ui::{
    PillTone, card, empty_state, hairline, m3_danger_icon_btn, m3_pill, m3_search_input,
    m3_text_danger_btn, page_header,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    Disableable as _, Sizable as _, StyledExt as _, VirtualListScrollHandle, WindowExt as _, h_flex,
    v_flex, v_virtual_list,
};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Size, Styled as _, Subscription, Window, div, px, rems,
};
use nyanq_core::formatters::{format_bytes, format_rate};
use nyanq_core::types::{ConnectionItem, CoreState};
use std::rc::Rc;

pub struct ConnectionsView {
    app: Entity<AppState>,
    search_input: Entity<InputState>,
    scroll_handle: VirtualListScrollHandle,
    filtered: Vec<ConnectionItem>,
    _subs: Vec<Subscription>,
}

impl ConnectionsView {
    pub fn new(app: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("按域名、IP、规则或代理链筛选…"));
        let sub1 = cx.observe(&app, |_, _, cx| cx.notify());
        let sub2 = cx.subscribe(&search_input, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            app,
            search_input,
            scroll_handle: VirtualListScrollHandle::new(),
            filtered: Vec::new(),
            _subs: vec![sub1, sub2],
        }
    }
}

impl Render for ConnectionsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = nyan_palette(cx);
        let query = self
            .search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let state = self.app.read(cx);
        let core_running = state.core_state == CoreState::Running;
        let down_rate = state.latest_traffic.down_bps;
        let up_rate = state.latest_traffic.up_bps;
        let total_conns = state.connections.connections.len();
        let down_total = state.connections.download_total;
        let up_total = state.connections.upload_total;

        self.filtered = state
            .connections
            .connections
            .iter()
            .filter(|c| {
                if query.is_empty() {
                    return true;
                }
                c.host.to_ascii_lowercase().contains(&query)
                    || c.destination_ip.to_ascii_lowercase().contains(&query)
                    || c.rule.to_ascii_lowercase().contains(&query)
                    || c.chain.to_ascii_lowercase().contains(&query)
                    || c.process.to_ascii_lowercase().contains(&query)
                    || c.conn_type.to_ascii_lowercase().contains(&query)
            })
            .cloned()
            .collect();

        let filtered_count = self.filtered.len();
        let subtitle = format!(
            "实时查看经过 Mihomo 的活动连接 · 下行 {} · 上行 {}",
            format_rate(down_rate),
            format_rate(up_rate)
        );

        let app_close_all = self.app.clone();
        // Qt: low-emphasis danger text button instead of heavy filled red
        let header_actions = vec![
            m3_text_danger_btn("connections-close-all", cx)
                .h_10()
                .px_3p5()
                .icon(IconName::Ban)
                .label("全部断开")
                .disabled(total_conns == 0)
                .on_click(move |_, window, cx| {
                    let app_c = app_close_all.clone();
                    window.open_alert_dialog(cx, move |alert, _, _| {
                        let app_ok = app_c.clone();
                        alert
                            .confirm()
                            .title("断开全部活动连接？")
                            .description(format!(
                                "将立即关闭当前 {} 条代理连接，正在进行的下载或长连接会中断。",
                                total_conns
                            ))
                            .ok_text("全部断开")
                            .ok_variant(ButtonVariant::Danger)
                            .cancel_text("取消")
                            .on_ok(move |_, _, cx| {
                                app_ok.update(cx, |s, cx| s.close_all_connections(cx));
                                true
                            })
                    });
                })
                .into_any_element(),
        ];

        let count_text = if query.is_empty() {
            format!("共 {total_conns} 条")
        } else {
            format!("匹配 {filtered_count} / {total_conns}")
        };

        let toolbar = h_flex()
            .w_full()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(rems(16.25))
                            .child(m3_search_input(&self.search_input, cx)),
                    )
                    .child(if core_running {
                        m3_pill("实时同步", PillTone::Success, true, cx)
                    } else {
                        m3_pill("内核未连接", PillTone::Neutral, true, cx)
                    })
                    .child(m3_pill(
                        format!("{total_conns} 个连接"),
                        PillTone::Info,
                        false,
                        cx,
                    ))
                    .child(m3_pill(
                        format!("↓ {}", format_bytes(down_total)),
                        PillTone::Neutral,
                        false,
                        cx,
                    ))
                    .child(m3_pill(
                        format!("↑ {}", format_bytes(up_total)),
                        PillTone::Neutral,
                        false,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(rems(0.6875))
                    .text_color(p.on_surface_variant)
                    .child(count_text),
            );

        let list_body = if self.filtered.is_empty() {
            let (title, desc) = if !core_running {
                ("内核未运行", "启动 Mihomo 后将自动显示实时活动连接")
            } else if !query.is_empty() {
                ("没有匹配的连接", "尝试放宽筛选关键词或清空搜索框")
            } else {
                ("暂无活动连接", "当设备产生网络请求时连接将自动出现在此处")
            };
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(empty_state(IconName::Network, title, desc, None, cx))
        } else {
            let item_sizes = Rc::new(vec![Size::new(px(0.), px(64.)); self.filtered.len()]);
            let scroll_handle = self.scroll_handle.clone();
            let list = v_virtual_list(
                cx.entity(),
                "connections-virtual-list",
                item_sizes,
                |view, visible_range, _window, cx| {
                    let app_c = view.app.clone();
                    let p = nyan_palette(cx);
                    visible_range
                        .map(|ix| {
                            let c = &view.filtered[ix];
                            let cid = c.id.clone();
                            let app_row = app_c.clone();
                            let show_ip = !c.destination_ip.is_empty()
                                && !c.host.starts_with(&c.destination_ip);
                            let proto_label = format!(
                                "{} · {}",
                                c.network.to_ascii_uppercase(),
                                c.conn_type.to_ascii_uppercase()
                            );
                            let dns_suffix = match c.dns_mode.as_str() {
                                "fake-ip" => " · fake-ip",
                                "redir-host" => " · DNS 反查",
                                _ => "",
                            };
                            let process_suffix = if c.process.is_empty() {
                                String::new()
                            } else {
                                format!(" · {}", c.process)
                            };
                            let host_display = if show_ip {
                                format!("{}  {}", c.host, c.destination_ip)
                            } else {
                                c.host.clone()
                            };

                            // Qt ConnectionDelegate: flat 64px row inside single outer card,
                            // 10px rounded hover fill, 1px indented bottom hairline.
                            v_flex()
                                .w_full()
                                .h(px(64.))
                                .justify_between()
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .px_3p5()
                                        .rounded(px(10.))
                                        .hover(move |s| s.bg(p.surface_container_high))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_size(rems(0.8125))
                                                        .font_semibold()
                                                        .text_color(p.on_surface)
                                                        .truncate()
                                                        .child(host_display),
                                                )
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px_1p5()
                                                                .py_0p5()
                                                                .rounded(px(6.))
                                                                .bg(p.primary.opacity(0.11))
                                                                .text_size(rems(0.625))
                                                                .font_semibold()
                                                                .text_color(p.primary)
                                                                .child(proto_label),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_size(rems(0.6875))
                                                                .text_color(p.on_surface_variant)
                                                                .truncate()
                                                                .child(format!(
                                                                    "{} · {}{}{}",
                                                                    if c.rule.is_empty() {
                                                                        "MATCH"
                                                                    } else {
                                                                        &c.rule
                                                                    },
                                                                    c.chain,
                                                                    dns_suffix,
                                                                    process_suffix
                                                                )),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .flex_shrink_0()
                                                .items_center()
                                                .gap_3()
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap_2p5()
                                                        .text_size(rems(0.6875))
                                                        .font_semibold()
                                                        .child(
                                                            div()
                                                                .text_color(p.chart_download)
                                                                .child(format!(
                                                                    "↓ {}",
                                                                    format_bytes(c.download)
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_color(p.chart_upload)
                                                                .child(format!(
                                                                    "↑ {}",
                                                                    format_bytes(c.upload)
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    m3_danger_icon_btn(
                                                        SharedString::from(format!(
                                                            "conn-close-{cid}"
                                                        )),
                                                        IconName::X,
                                                        "断开连接",
                                                        cx,
                                                    )
                                                    .small()
                                                    .on_click(move |_, _, cx| {
                                                        app_row.update(cx, |s, cx| {
                                                            s.close_connection(cid.clone(), cx)
                                                        });
                                                    }),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .mx_4()
                                        .h_px()
                                        .bg(p.outline_variant.opacity(0.65)),
                                )
                        })
                        .collect()
                },
            )
            .track_scroll(&scroll_handle);

            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(list)
                .vertical_scrollbar(&scroll_handle)
        };

        // Single outer 20px M3Card containing toolbar + divider + flat list (matching Qt)
        v_flex()
            .size_full()
            .px_8()
            .pt_4()
            .pb_5()
            .gap_3p5()
            .child(page_header("连接", subtitle, header_actions, cx))
            .child(
                card(cx)
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px_5()
                    .py_3p5()
                    .gap_2p5()
                    .child(toolbar)
                    .child(hairline(cx))
                    .child(list_body),
            )
    }
}
