use crate::state::AppState;
use crate::ui::{card, empty_state, page_header};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, VirtualListScrollHandle, h_flex, v_flex,
    v_virtual_list,
};
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Size, Styled as _,
    Subscription, Window, div, px,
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
        let query = self.search_input.read(cx).value().trim().to_ascii_lowercase();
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
        let app_refresh = self.app.clone();
        let header_actions = vec![
            Button::new("rules-refresh")
                .secondary()
                .small()
                .icon(IconName::RefreshCw)
                .label("刷新规则")
                .disabled(!core_running)
                .on_click(move |_, _, cx| {
                    app_refresh.update(cx, |s, cx| s.refresh_rules(cx));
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
                    .items_center()
                    .gap_2()
                    .child(Tag::secondary().small().child(if query.is_empty() {
                        format!("共 {total} 条")
                    } else {
                        format!("{matched} / {total} 条")
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("规则按从上到下的顺序匹配"),
                    ),
            );

        let list_area = if self.filtered.is_empty() {
            let (title, desc) = if !core_running {
                ("内核未运行", "启动 Mihomo 后将自动加载分流规则列表")
            } else if !query.is_empty() {
                ("没有匹配的规则", "请尝试其他关键字或清空筛选条件")
            } else {
                ("暂无分流规则", "当前配置未定义规则，流量将按默认模式处理")
            };
            card(cx)
                .flex_1()
                .justify_center()
                .child(empty_state(IconName::ListFilter, title, desc, None))
        } else {
            let item_sizes = Rc::new(vec![Size::new(px(0.), px(46.)); self.filtered.len()]);
            let scroll_handle = self.scroll_handle.clone();
            let list = v_virtual_list(
                cx.entity(),
                "rules-virtual-list",
                item_sizes,
                |view, visible_range, _window, cx| {
                    visible_range
                        .map(|ix| {
                            let r = &view.filtered[ix];
                            let proxy_tag = if r.proxy.eq_ignore_ascii_case("DIRECT") {
                                Tag::success().small().child(r.proxy.clone())
                            } else if r.proxy.eq_ignore_ascii_case("REJECT") {
                                Tag::danger().small().child(r.proxy.clone())
                            } else {
                                Tag::primary().small().child(r.proxy.clone())
                            };
                            div()
                                .w_full()
                                .pb_1p5()
                                .child(
                                    h_flex()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .px_3p5()
                                        .py_2()
                                        .rounded(cx.theme().radius)
                                        .bg(cx.theme().group_box)
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .items_center()
                                                .gap_2p5()
                                                .child(
                                                    Tag::secondary()
                                                        .small()
                                                        .child(r.rule_type.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_sm()
                                                        .text_color(cx.theme().foreground)
                                                        .truncate()
                                                        .child(if r.payload.is_empty() {
                                                            "全部剩余流量".to_string()
                                                        } else {
                                                            r.payload.clone()
                                                        }),
                                                ),
                                        )
                                        .child(proxy_tag),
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
            .child(page_header(
                "规则",
                "查看 Mihomo 当前生效的分流规则与目标策略",
                header_actions,
                cx,
            ))
            .child(toolbar)
            .child(list_area)
    }
}
