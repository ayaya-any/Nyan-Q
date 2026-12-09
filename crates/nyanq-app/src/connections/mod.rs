use crate::state::AppState;
use crate::ui::{card, empty_state, page_header};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, VirtualListScrollHandle,
    WindowExt as _, h_flex, v_flex, v_virtual_list,
};
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString, Size,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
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
            cx.new(|cx| InputState::new(window, cx).placeholder("按域名、IP、规则、进程或代理链筛选…"));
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
        let query = self.search_input.read(cx).value().trim().to_ascii_lowercase();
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
            "实时速率：下载 {} · 上传 {}",
            format_rate(down_rate),
            format_rate(up_rate)
        );

        let app_close_all = self.app.clone();
        let header_actions = vec![
            Button::new("connections-close-all")
                .danger()
                .small()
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

        let toolbar = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .max_w_96()
                    .child(Input::new(&self.search_input).small().cleanable(true)),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .child(if core_running {
                        Tag::success().small().child("实时监控")
                    } else {
                        Tag::secondary().small().child("未连接")
                    })
                    .child(Tag::secondary().small().child(format!("活跃 {total_conns}")))
                    .child(Tag::info().small().child(format!("↓ {}", format_bytes(down_total))))
                    .child(Tag::warning().small().child(format!("↑ {}", format_bytes(up_total))))
                    .when(!query.is_empty(), |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("匹配 {filtered_count} 条")),
                        )
                    }),
            );

        let list_area = if self.filtered.is_empty() {
            let (title, desc) = if !core_running {
                ("内核未运行", "启动 Mihomo 后将自动显示实时活动连接")
            } else if !query.is_empty() {
                ("没有匹配的连接", "尝试放宽筛选关键词或清空搜索框")
            } else {
                ("暂无活动连接", "当设备产生网络请求时连接将自动出现在此处")
            };
            card(cx)
                .flex_1()
                .justify_center()
                .child(empty_state(IconName::Network, title, desc, None))
        } else {
            let item_sizes = Rc::new(vec![Size::new(px(0.), px(72.)); self.filtered.len()]);
            let scroll_handle = self.scroll_handle.clone();
            let list = v_virtual_list(
                cx.entity(),
                "connections-virtual-list",
                item_sizes,
                |view, visible_range, _window, cx| {
                    let app_c = view.app.clone();
                    visible_range
                        .map(|ix| {
                            let c = &view.filtered[ix];
                            let cid = c.id.clone();
                            let app_row = app_c.clone();
                            let show_ip = !c.destination_ip.is_empty()
                                && !c.host.starts_with(&c.destination_ip);
                            let dns_badge = match c.dns_mode.as_str() {
                                "fake-ip" => Some("fake-ip"),
                                "redir-host" => Some("DNS 反查"),
                                _ => None,
                            };

                            div()
                                .w_full()
                                .pb_2()
                                .child(
                                    h_flex()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .px_4()
                                        .py_2p5()
                                        .rounded(cx.theme().radius)
                                        .bg(cx.theme().group_box)
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_1()
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            div()
                                                                .text_sm()
                                                                .font_medium()
                                                                .text_color(cx.theme().foreground)
                                                                .truncate()
                                                                .child(c.host.clone()),
                                                        )
                                                        .when(show_ip, |el| {
                                                            el.child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(
                                                                        cx.theme().muted_foreground,
                                                                    )
                                                                    .child(c.destination_ip.clone()),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .child(
                                                            Tag::secondary().small().child(format!(
                                                                "{} · {}",
                                                                c.network, c.conn_type
                                                            )),
                                                        )
                                                        .when_some(dns_badge, |el, label| {
                                                            el.child(Tag::info().small().child(label))
                                                        })
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(
                                                                    cx.theme().muted_foreground,
                                                                )
                                                                .truncate()
                                                                .child(format!(
                                                                    "{} · {}{}",
                                                                    if c.rule.is_empty() {
                                                                        "MATCH"
                                                                    } else {
                                                                        &c.rule
                                                                    },
                                                                    c.chain,
                                                                    if c.process.is_empty() {
                                                                        String::new()
                                                                    } else {
                                                                        format!(" · {}", c.process)
                                                                    }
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
                                                    v_flex()
                                                        .items_end()
                                                        .text_xs()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(format!(
                                                            "↓ {}",
                                                            format_bytes(c.download)
                                                        ))
                                                        .child(format!(
                                                            "↑ {}",
                                                            format_bytes(c.upload)
                                                        )),
                                                )
                                                .child(
                                                    Button::new(SharedString::from(format!("conn-close-{cid}")))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(IconName::X)
                                                        .tooltip("断开连接")
                                                        .on_click(move |_, _, cx| {
                                                            app_row.update(cx, |s, cx| {
                                                                s.close_connection(cid.clone(), cx)
                                                            });
                                                        }),
                                                ),
                                        ),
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

        v_flex()
            .size_full()
            .p_6()
            .gap_4()
            .child(page_header("连接", subtitle, header_actions, cx))
            .child(toolbar)
            .child(list_area)
    }
}
