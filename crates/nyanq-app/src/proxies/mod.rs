use crate::state::AppState;
use crate::theme::nyan_palette;
use crate::ui::{
    PillTone, card, empty_state, hairline, m3_filter_chip, m3_node_delay_pill, m3_pill, page_header,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Icon, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    Context, Entity, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render,
    SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px, rems,
};
use nyanq_core::formatters::proxy_type_display;

pub struct ProxiesView {
    app: Entity<AppState>,
}

impl ProxiesView {
    pub fn new(app: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |_, _, cx| cx.notify()).detach();
        Self { app }
    }
}

impl Render for ProxiesView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.app.read(cx);
        let p = nyan_palette(cx);
        let groups = state.groups.clone();
        let testing = state.testing_group;

        let active_group_name = state
            .selected_group
            .clone()
            .filter(|n| groups.iter().any(|g| &g.name == n))
            .or_else(|| groups.first().map(|g| g.name.clone()));

        let active_group = active_group_name
            .as_deref()
            .and_then(|name| groups.iter().find(|g| g.name == name))
            .cloned();

        let current_group_nodes = active_group.as_ref().map(|g| g.nodes.len()).unwrap_or(0);
        let subtitle = if groups.is_empty() {
            "暂无可用代理组 · 启动内核后将自动加载".to_string()
        } else {
            format!(
                "{} 个代理组 · 当前组 {} 个节点 · 单击切换节点，右键单节点测速",
                groups.len(),
                current_group_nodes
            )
        };

        let app_test_all = self.app.clone();
        let active_for_test = active_group_name.clone();
        let header_actions = vec![
            // Qt M3Button::Tonal
            Button::new("proxies-test-all")
                .secondary()
                .h_10()
                .px_4()
                .icon(IconName::Gauge)
                .label("全部测速")
                .loading(testing)
                .disabled(active_for_test.is_none() || testing)
                .on_click(move |_, _, cx| {
                    if let Some(g) = active_for_test.clone() {
                        app_test_all.update(cx, |s, cx| s.test_group_delays(g, cx));
                    }
                })
                .into_any_element(),
        ];

        let app_for_chips = self.app.clone();
        let chips_row = h_flex()
            .id("proxies-group-chips")
            .w_full()
            .h(px(53.))
            .flex_shrink_0()
            .items_start()
            .overflow_x_scrollbar()
            .gap_2()
            .pt(px(3.))
            .children(groups.iter().map(|g| {
                let is_sel = active_group_name.as_deref() == Some(g.name.as_str());
                let gname = g.name.clone();
                let app_c = app_for_chips.clone();
                m3_filter_chip(
                    SharedString::from(format!("proxy-group-chip-{}", g.name)),
                    g.name.clone(),
                    is_sel,
                    move |_, cx| {
                        app_c.update(cx, |s, cx| {
                            s.selected_group = Some(gname.clone());
                            cx.notify();
                        });
                    },
                    cx,
                )
            }));

        let body = if let Some(group) = active_group {
            let is_selectable = group.is_selectable();
            let app_select = self.app.clone();
            let app_delay = self.app.clone();
            let group_name = group.name.clone();
            let current_now = group.now.clone();
            let group_type_zh = proxy_type_display(&group.group_type);
            let type_tone = if group.is_selectable() {
                PillTone::Info
            } else {
                PillTone::Neutral
            };

            card(cx)
                .flex_1()
                .min_h_0()
                .w_full()
                .px(px(18.))
                .pt(px(15.))
                .gap_2p5()
                .child(
                    h_flex()
                        .w_full()
                        .flex_shrink_0()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(rems(0.9375))
                                        .font_semibold()
                                        .text_color(p.on_surface)
                                        .truncate()
                                        .child(group.name.clone()),
                                )
                                .child(m3_pill(group_type_zh, type_tone, false, cx))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.on_surface_variant)
                                        .truncate()
                                        .child(if current_now.is_empty() {
                                            "自动选择".to_string()
                                        } else {
                                            format!("当前 · {current_now}")
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(p.on_surface_variant)
                                .child(format!("共 {} 个节点", group.nodes.len())),
                        ),
                )
                .child(hairline(cx))
                .child(
                    div()
                        .id("proxies-nodes-scroll")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .bg(p.background)
                        .overflow_y_scrollbar()
                        .p_0p5()
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .gap_3()
                                .children(group.nodes.into_iter().map(|node| {
                                    let selected = node.name == current_now;
                                    let nname = node.name.clone();
                                    let nname_r = node.name.clone();
                                    let gname = group_name.clone();
                                    let app_s = app_select.clone();
                                    let app_d = app_delay.clone();
                                    let proto = proxy_type_display(&node.node_type);

                                    let bg_color = if selected {
                                        p.secondary_container
                                    } else {
                                        p.surface_container
                                    };
                                    let border_color = if selected {
                                        p.secondary.opacity(0.68)
                                    } else {
                                        p.outline_variant
                                    };
                                    let name_color = if selected {
                                        p.on_secondary_container
                                    } else {
                                        p.on_surface
                                    };
                                    let proto_color = if selected {
                                        p.on_secondary_container.opacity(0.78)
                                    } else {
                                        p.on_surface_variant
                                    };

                                    // Qt ProxyNodeCard: 208x84, radius 16px, secondaryContainer selection + 16px circular check badge
                                    v_flex()
                                        .id(SharedString::from(format!(
                                            "proxy-node-{}:{}",
                                            group_name, node.name
                                        )))
                                        .w(rems(13.0))
                                        .h(rems(5.25))
                                        .px_4()
                                        .py_3()
                                        .justify_between()
                                        .rounded(px(16.))
                                        .bg(bg_color)
                                        .border_1()
                                        .border_color(border_color)
                                        .when(is_selectable && !selected, |el| {
                                            el.cursor_pointer()
                                                .hover(move |s| s.bg(p.surface_container_high))
                                        })
                                        .when(is_selectable && selected, |el| el.cursor_pointer())
                                        .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                                            if ev.click_count >= 2 {
                                                app_d.update(cx, |s, cx| {
                                                    s.test_single_node_delay(nname.clone(), cx)
                                                });
                                            } else if is_selectable {
                                                app_s.update(cx, |s, cx| {
                                                    s.select_proxy(gname.clone(), nname.clone(), cx)
                                                });
                                            }
                                        })
                                        .on_mouse_down(MouseButton::Right, {
                                            let app_r = app_delay.clone();
                                            move |_, _, cx| {
                                                app_r.update(cx, |s, cx| {
                                                    s.test_single_node_delay(nname_r.clone(), cx)
                                                });
                                            }
                                        })
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .items_center()
                                                .justify_between()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_size(rems(0.8125))
                                                        .font_semibold()
                                                        .text_color(name_color)
                                                        .truncate()
                                                        .child(node.name.clone()),
                                                )
                                                .when(selected, |el| {
                                                    el.child(
                                                        div()
                                                            .w(px(17.))
                                                            .h(px(17.))
                                                            .flex_shrink_0()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .rounded_full()
                                                            .bg(p.secondary)
                                                            .child(
                                                                Icon::new(IconName::Check)
                                                                    .size(px(11.))
                                                                    .text_color(p.on_secondary),
                                                            ),
                                                    )
                                                }),
                                        )
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_size(rems(0.6875))
                                                        .text_color(proto_color)
                                                        .truncate()
                                                        .child(proto),
                                                )
                                                .child(m3_node_delay_pill(
                                                    &node.name,
                                                    &node.node_type,
                                                    node.delay,
                                                    selected,
                                                    cx,
                                                )),
                                        )
                                })),
                        ),
                )
        } else {
            card(cx)
                .flex_1()
                .justify_center()
                .child(empty_state(
                    IconName::ArrowLeftRight,
                    "暂无代理节点",
                    "请先在「配置」页导入订阅并启动 Mihomo 内核",
                    None,
                    cx,
                ))
        };

        // Fixed sticky header + filter chips; only the node grid inside the card scrolls
        v_flex()
            .size_full()
            .px_8()
            .pt(px(18.))
            .pb(px(22.))
            .gap_3()
            .child(page_header("代理", subtitle, header_actions, cx))
            .when(!groups.is_empty(), |el| el.child(chips_row))
            .child(body)
    }
}
