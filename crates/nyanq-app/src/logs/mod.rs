use crate::state::AppState;
use crate::ui::{card, empty_state, hairline, page_header};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _, VirtualListScrollHandle, h_flex, v_flex,
    v_virtual_list,
};
use gpui_kit::{
    Context, Entity, IntoElement, ParentElement as _, Render, ScrollStrategy, Size, Styled as _,
    Window, div, px,
};
use nyanq_core::paths::AppPaths;
use nyanq_core::types::{LogEntry, LogLevel};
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
        let state = self.app.read(cx);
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

        let app_clear = self.app.clone();
        let toolbar = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_base()
                            .font_semibold()
                            .text_color(cx.theme().foreground)
                            .child("运行日志"),
                    )
                    .child(
                        TabBar::new("logs-level-filter")
                            .segmented()
                            .small()
                            .selected_index(filter_ix)
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.min_level = match *ix {
                                    1 => LogLevel::Info,
                                    2 => LogLevel::Warning,
                                    3 => LogLevel::Error,
                                    _ => LogLevel::Debug,
                                };
                                cx.notify();
                            }))
                            .child(Tab::new().label("全部"))
                            .child(Tab::new().label("信息"))
                            .child(Tab::new().label("警告"))
                            .child(Tab::new().label("错误")),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        Switch::new("logs-auto-scroll")
                            .small()
                            .checked(self.auto_scroll)
                            .label("自动滚动")
                            .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                this.auto_scroll = *checked;
                                cx.notify();
                            })),
                    )
                    .child(Tag::secondary().small().child(format!("{count} 条")))
                    .child(
                        Button::new("logs-clear")
                            .ghost()
                            .small()
                            .icon(IconName::Trash)
                            .tooltip("清空视图日志")
                            .on_click(move |_, _, cx| {
                                app_clear.update(cx, |s, cx| s.clear_logs(cx));
                            }),
                    )
                    .child(
                        Button::new("logs-open-file")
                            .secondary()
                            .small()
                            .icon(IconName::FolderOpen)
                            .label("日志文件")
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

        let log_body = if self.filtered.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(empty_state(
                    IconName::Terminal,
                    "暂无日志输出",
                    "应用事件与 Mihomo 内核日志将实时显示在此",
                    None,
                ))
        } else {
            let item_sizes = Rc::new(vec![Size::new(px(0.), px(28.)); self.filtered.len()]);
            let scroll_handle = self.scroll_handle.clone();
            let list = v_virtual_list(
                cx.entity(),
                "logs-virtual-list",
                item_sizes,
                |view, visible_range, _window, cx| {
                    visible_range
                        .map(|ix| {
                            let entry = &view.filtered[ix];
                            let ts = entry.timestamp.format("%H:%M:%S").to_string();
                            let (lvl_text, lvl_color) = match entry.level {
                                LogLevel::Debug => ("DEBUG", cx.theme().muted_foreground),
                                LogLevel::Info => ("INFO ", cx.theme().info),
                                LogLevel::Warning => ("WARN ", cx.theme().warning),
                                LogLevel::Error => ("ERROR", cx.theme().danger),
                            };
                            h_flex()
                                .w_full()
                                .items_center()
                                .gap_2p5()
                                .px_2()
                                .py_0p5()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_xs()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_color(cx.theme().muted_foreground)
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
                                        .text_color(cx.theme().foreground)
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
                .child(list)
                .vertical_scrollbar(&scroll_handle)
        };

        v_flex()
            .size_full()
            .p_6()
            .gap_4()
            .child(page_header(
                "日志",
                "查看 Nyan-Q 应用与 Mihomo 内核实时输出（最多保留 3000 条）",
                [],
                cx,
            ))
            .child(
                card(cx)
                    .flex_1()
                    .min_h_0()
                    .child(toolbar)
                    .child(hairline(cx))
                    .child(log_body),
            )
    }
}
