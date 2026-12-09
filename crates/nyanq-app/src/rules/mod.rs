use crate::state::AppState;
use crate::theme::nyan_palette;
use crate::ui::{
    PillTone, card, empty_state, hairline, m3_icon_btn, m3_pill, m3_search_input, page_header,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    Disableable as _, Sizable as _, StyledExt as _, VirtualListScrollHandle, h_flex, v_flex,
    v_virtual_list,
};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Size, Styled as _, Subscription, Window, div, px, rems,
};
use nyanq_core::types::{CoreState, RuleItem};
use std::rc::Rc;

pub struct RulesView {
    app: Entity<AppState>,
    search_input: Entity<InputState>,
    scroll_handle: VirtualListScrollHandle,
    filtered: Vec<RuleItem>,
    _subs: Vec<Subscription>,
}

impl RulesView {
    pub fn new(app: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("按规则类型、匹配条件或目标策略搜索…"));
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

impl Render for RulesView {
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
        let total = state.rules.len();

        self.filtered = state
            .rules
            .iter()
            .filter(|r| {
                if query.is_empty() {
                    return true;
                }
                r.rule_type.to_ascii_lowercase().contains(&query)
                    || r.payload.to_ascii_lowercase().contains(&query)
                    || r.proxy.to_ascii_lowercase().contains(&query)
            })
            .cloned()
            .collect();

        let matched = self.filtered.len();
        let subtitle = if core_running {
            format!("当前配置共 {total} 条规则，已由 Mihomo 加载并生效。")
        } else {
            "内核未运行，启动 Mihomo 后将自动加载分流规则。".to_string()
        };

        let app_refresh = self.app.clone();
        let count_pill = m3_pill(
            if query.is_empty() {
                format!("{total} 条规则")
            } else {
                format!("匹配 {matched} / {total}")
            },
            PillTone::Neutral,
            false,
            cx,
        );

        let toolbar = h_flex()
            .w_full()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .w(rems(20.625))
                            .child(m3_search_input(&self.search_input, cx)),
                    )
                    .child(count_pill),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(rems(0.6875))
                            .text_color(p.on_surface_variant)
                            .child("规则按从上到下的顺序匹配"),
                    )
                    .child(
                        m3_icon_btn("rules-refresh", IconName::RefreshCw, "刷新规则")
                            .small()
                            .disabled(!core_running)
                            .on_click(move |_, _, cx| {
                                app_refresh.update(cx, |s, cx| s.refresh_rules(cx));
                            }),
                    ),
            );

        let list_body = if self.filtered.is_empty() {
            let (title, desc) = if !core_running {
                ("内核未运行", "启动 Mihomo 后将自动加载分流规则列表")
            } else if !query.is_empty() {
                ("没有匹配的规则", "请尝试其他关键字或清空筛选条件")
            } else {
                ("暂无分流规则", "当前配置未定义规则，流量将按默认模式处理")
            };
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(empty_state(IconName::ListFilter, title, desc, None, cx))
        } else {
            let item_sizes = Rc::new(vec![Size::new(px(0.), px(52.)); self.filtered.len()]);
            let scroll_handle = self.scroll_handle.clone();
            let list = v_virtual_list(
                cx.entity(),
                "rules-virtual-list",
                item_sizes,
                |view, visible_range, _window, cx| {
                    let p = nyan_palette(cx);
                    visible_range
                        .map(|ix| {
                            let r = &view.filtered[ix];
                            let is_direct = r.proxy.eq_ignore_ascii_case("DIRECT");
                            // Qt RuleDelegate: DIRECT uses surfaceContainerHighest neutral; all other proxies use secondary tint
                            let (proxy_bg, proxy_fg) = if is_direct {
                                (p.surface_container_highest, p.on_surface_variant)
                            } else {
                                (p.secondary.opacity(0.12), p.secondary)
                            };

                            v_flex()
                                .w_full()
                                .h(px(52.))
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
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .items_center()
                                                .gap_3()
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .h(px(22.))
                                                        .max_w(px(138.))
                                                        .px_2()
                                                        .flex()
                                                        .items_center()
                                                        .rounded(px(7.))
                                                        .bg(p.surface_container_high)
                                                        .text_size(rems(0.625))
                                                        .font_semibold()
                                                        .text_color(p.on_surface_variant)
                                                        .truncate()
                                                        .child(r.rule_type.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(p.on_surface)
                                                        .truncate()
                                                        .child(if r.payload.is_empty() {
                                                            "全部剩余流量".to_string()
                                                        } else {
                                                            r.payload.clone()
                                                        }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .h(px(22.))
                                                .max_w(px(190.))
                                                .px_2p5()
                                                .flex()
                                                .items_center()
                                                .rounded(px(7.))
                                                .bg(proxy_bg)
                                                .text_size(rems(0.625))
                                                .font_semibold()
                                                .text_color(proxy_fg)
                                                .truncate()
                                                .child(r.proxy.clone()),
                                        ),
                                )
                                .child(div().mx_4().h_px().bg(p.outline_variant.opacity(0.65)))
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

        // Single outer 20px M3Card containing search bar + divider + flat rule list
        v_flex()
            .size_full()
            .px_8()
            .pt_4()
            .pb_5()
            .gap_3p5()
            .child(page_header("规则", subtitle, [], cx))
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
