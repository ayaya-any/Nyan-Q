use crate::state::AppState;
use crate::ui::{card, delay_pill, empty_state, hairline, page_header};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    Context, Entity, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render,
    SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, rems,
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
        let theme = cx.theme();
        let groups = state.groups.clone();
        let testing = state.testing_group;

        let active_group_name = state
            .selected_group
            .clone()
            .filter(|n| groups.iter().any(|g| &g.name == n))
            .or_else(|| groups.first().map(|g| g.name.clone()));

        let total_nodes: usize = groups.iter().map(|g| g.nodes.len()).sum();
        let subtitle = if groups.is_empty() {
            "暂无可用代理组 · 启动内核后将自动加载".to_string()
        } else {
            format!(
                "{} 个代理组 · {} 个可用节点 · 单击切换节点，右键单节点测速",
                groups.len(),
                total_nodes
            )
        };

        let app_test_all = self.app.clone();
        let active_for_test = active_group_name.clone();
        let header_actions = vec![
            Button::new("proxies-test-all")
                .primary()
                .small()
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

        let active_group = active_group_name
            .as_deref()
            .and_then(|name| groups.iter().find(|g| g.name == name))
            .cloned();

        let app_for_chips = self.app.clone();
        let chips_row = h_flex()
            .id("proxies-group-chips")
            .w_full()
            .overflow_x_scrollbar()
            .gap_2()
            .pb_1()
            .children(groups.iter().map(|g| {
                let is_sel = active_group_name.as_deref() == Some(g.name.as_str());
                let gname = g.name.clone();
                let app_c = app_for_chips.clone();
                let mut btn = Button::new(SharedString::from(format!("proxy-group-chip-{}", g.name)))
                    .small()
                    .label(format!("{} ({})", g.name, g.nodes.len()))
                    .on_click(move |_, _, cx| {
                        app_c.update(cx, |s, cx| {
                            s.selected_group = Some(gname.clone());
                            cx.notify();
                        });
                    });
                btn = if is_sel { btn.primary() } else { btn.secondary() };
                btn
            }));

        let body = if let Some(group) = active_group {
            let is_selectable = group.is_selectable();
            let app_select = self.app.clone();
            let app_delay = self.app.clone();
            let group_name = group.name.clone();
            let current_now = group.now.clone();

            card(cx)
                .w_full()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_base()
                                        .font_semibold()
                                        .text_color(theme.foreground)
                                        .child(group.name.clone()),
                                )
                                .child(Tag::secondary().small().child(group.group_type.clone()))
                                .when(!current_now.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(format!("当前：{}", current_now)),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!("{} 个节点", group.nodes.len())),
                        ),
                )
                .child(hairline(cx))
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

                            let border_color = if selected {
                                cx.theme().primary
                            } else {
                                cx.theme().border
                            };
                            let bg_color = if selected {
                                cx.theme().primary.opacity(if cx.theme().is_dark() { 0.14 } else { 0.08 })
                            } else {
                                cx.theme().background
                            };

                            v_flex()
                                .id(SharedString::from(format!("proxy-node-{}:{}", group_name, node.name)))
                                .w(rems(13.5))
                                .min_w(rems(12.5))
                                .p_3()
                                .gap_2()
                                .rounded(cx.theme().radius)
                                .bg(bg_color)
                                .border_1()
                                .border_color(border_color)
                                .when(is_selectable, |el| {
                                    el.cursor_pointer().hover(|s| {
                                        s.border_color(cx.theme().primary.opacity(0.75))
                                    })
                                })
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
                                                .text_sm()
                                                .font_medium()
                                                .text_color(cx.theme().foreground)
                                                .truncate()
                                                .child(node.name.clone()),
                                        )
                                        .when(selected, |el| {
                                            el.child(
                                                Icon::new(IconName::Check)
                                                    .small()
                                                    .text_color(cx.theme().primary),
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
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .truncate()
                                                .child(proto),
                                        )
                                        .child(delay_pill(&node.name, node.delay, cx)),
                                )
                        })),
                )
        } else {
            card(cx).py_12().child(empty_state(
                IconName::ArrowLeftRight,
                "暂无代理节点",
                "请先在「配置」页导入订阅并启动 Mihomo 内核",
                None,
            ))
        };

        v_flex()
            .id("proxies-page-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .p_6()
            .gap_4()
            .child(page_header("代理", subtitle, header_actions, cx))
            .when(!groups.is_empty(), |el| el.child(chips_row))
            .child(body)
    }
}
