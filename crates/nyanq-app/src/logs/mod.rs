use crate::state::AppState;
use crate::theme::nyan_palette;
use crate::ui::{card, empty_state, hairline, m3_icon_btn, m3_segmented, page_header};
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, StyledExt as _, VirtualListScrollHandle, h_flex, v_flex, v_virtual_list,
};
use gpui_kit::{
    Context, Entity, IntoElement, ParentElement as _, Render, ScrollStrategy, Size, Styled as _,
    Window, div, px, rems,
};
use nyanq_core::paths::AppPaths;
use nyanq_core::types::{CoreState, LogEntry, LogLevel};
use std::rc::Rc;

pub struct LogsView {
    app: Entity<AppState>,
    min_level: LogLevel,
    auto_scroll: bool,
    scroll_handle: VirtualListScrollHandle,
    filtered: Vec<LogEntry>,
    last_count: usize,
}

impl LogsView {
    pub fn new(app: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |_, _, cx| cx.notify()).detach();
        Self {
            app,
            min_level: LogLevel::Debug,
            auto_scroll: true,
            scroll_handle: VirtualListScrollHandle::new(),
            filtered: Vec::new(),
            last_count: 0,
        }
    }
}

impl Render for LogsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = nyan_palette(cx);
        let state = self.app.read(cx);
        let core_running = state.core_state == CoreState::Running;
        let total_logs = state.logs.len();
        let min_lvl = self.min_level;
        self.filtered = state
            .logs
            .iter()
            .filter(|e| e.level >= min_lvl)
            .cloned()
            .collect();

        let count = self.filtered.len();
        if self.auto_scroll && count > 0 && count != self.last_count {
            self.scroll_handle
                .scroll_to_item(count - 1, ScrollStrategy::Bottom);
        }
        self.last_count = count;

        let filter_ix = match self.min_level {
            LogLevel::Debug => 0,
            LogLevel::Info => 1,
            LogLevel::Warning => 2,
            LogLevel::Error => 3,
        };

        let subtitle = if core_running {
            "日志通过标准输出实时捕获，最多保留 3000 条。".to_string()
        } else {
            "内核未运行，将显示 Nyan-Q 应用日志及历史输出。".to_string()
        };

        let view_ent = cx.entity();
        let app_clear = self.app.clone();
        let toolbar = h_flex()
            .w_full()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_size(rems(0.9375))
                            .font_semibold()
                            .text_color(p.on_surface)
                            .child("运行日志"),
                    )
                    .child(
                        div().w(rems(15.5)).child(m3_segmented(
                            "logs-level-filter",
                            &["全部", "信息", "警告", "错误"],
                            filter_ix,
                            true,
                            move |ix, _, cx| {
                                view_ent.update(cx, |this, cx| {
                                    this.min_level = match ix {
                                        1 => LogLevel::Info,
                                        2 => LogLevel::Warning,
                                        3 => LogLevel::Error,
                                        _ => LogLevel::Debug,
                                    };
                                    cx.notify();
                                });
                            },
                            cx,
                        )),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.on_surface_variant)
                            .child("自动滚动"),
                    )
                    .child(
                        Switch::new("logs-auto-scroll")
                            .checked(self.auto_scroll)
                            .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                this.auto_scroll = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_size(rems(0.6875))
                            .text_color(p.on_surface_variant)
                            .child(format!("{count} / {total_logs} 条")),
                    )
                    .child(
                        m3_icon_btn("logs-clear", IconName::Trash, "清空视图日志").on_click(
                            move |_, _, cx| {
                                app_clear.update(cx, |s, cx| s.clear_logs(cx));
                            },
                        ),
                    )
                    .child(
                        m3_icon_btn("logs-open-file", IconName::FolderOpen, "打开日志文件")
                            .on_click(|_, _, _| {
                                let log_file = AppPaths::log_file();
                                let target = if log_file.is_file() {
                                    log_file
                                } else {
                                    AppPaths::data_dir()
                                };
                                let _ = nyanq_core::update_checker::UpdateChecker::reveal_in_explorer(
                                    &target,
                                );
                            }),
                    ),
            );

        // Qt LogsPage embeds a rounded 14px bordered log console area
        let log_body = if self.filtered.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(14.))
                .bg(p.background)
                .border_1()
                .border_color(p.outline_variant)
                .child(empty_state(
                    IconName::Terminal,
                    "暂无日志输出",
                    "应用事件与 Mihomo 内核日志将实时显示在此",
                    None,
                    cx,
                ))
        } else {
            let item_sizes = Rc::new(vec![Size::new(px(0.), px(26.)); self.filtered.len()]);
            let scroll_handle = self.scroll_handle.clone();
            let list = v_virtual_list(
                cx.entity(),
                "logs-virtual-list",
                item_sizes,
                |view, visible_range, _window, cx| {
                    let p = nyan_palette(cx);
                    visible_range
                        .map(|ix| {
                            let entry = &view.filtered[ix];
                            let ts = entry.timestamp.format("%H:%M:%S").to_string();
                            // Qt log colors: INFO uses primary (purple in Light / blue in Dark);
                            // ERROR tints the entire message line in p.error.
                            let (lvl_text, lvl_color, msg_color) = match entry.level {
                                LogLevel::Debug => (
                                    "DEBUG",
                                    p.on_surface_variant.opacity(0.75),
                                    p.on_surface_variant,
                                ),
                                LogLevel::Info => ("INFO ", p.primary, p.on_surface),
                                LogLevel::Warning => ("WARN ", p.warning, p.on_surface),
                                LogLevel::Error => ("ERROR", p.error, p.error),
                            };
                            h_flex()
                                .w_full()
                                .h(px(26.))
                                .items_center()
                                .gap_2p5()
                                .px_2()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_xs()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_color(p.on_surface_variant.opacity(0.65))
                                        .child(ts),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .font_semibold()
                                        .text_color(lvl_color)
                                        .child(lvl_text),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(msg_color)
                                        .truncate()
                                        .child(entry.message.clone()),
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
                .p_2p5()
                .rounded(px(14.))
                .bg(p.background)
                .border_1()
                .border_color(p.outline_variant)
                .overflow_hidden()
                .child(list)
                .vertical_scrollbar(&scroll_handle)
        };

        v_flex()
            .size_full()
            .px_8()
            .pt_4()
            .pb_5()
            .gap_3p5()
            .child(page_header("日志", subtitle, [], cx))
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
                    .child(log_body),
            )
    }
}
