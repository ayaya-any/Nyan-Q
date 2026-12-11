use crate::state::AppState;
use crate::theme::nyan_palette;
use crate::ui::{
    empty_state, hairline, m3_icon_btn, m3_segmented, page_header, workspace_list_card,
    workspace_page,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Editor, EditorState, TextDecoration, TextDecorationCollection};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Sizable as _, StyledExt as _, h_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div, px, rems,
};
use nyanq_core::paths::AppPaths;
use nyanq_core::types::{CoreState, LogLevel};
use std::fmt::Write as _;

const LOG_ROW_HEIGHT: f32 = 15.;

#[derive(Clone, Copy, PartialEq, Eq)]
struct LogDocumentRevision {
    newest: Option<u64>,
    min_level: LogLevel,
    dark: bool,
}

pub struct LogsView {
    app: Entity<AppState>,
    min_level: LogLevel,
    auto_scroll: bool,
    editor: Entity<EditorState>,
    decorations: TextDecorationCollection,
    document_revision: Option<LogDocumentRevision>,
    entry_offsets: Vec<(u64, usize)>,
}

impl LogsView {
    pub fn new(app: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |_, _, cx| cx.notify()).detach();
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(false)
                .soft_wrap(false)
                .scroll_beyond_last_line(Some(0))
        });
        let decorations = editor.update(cx, |editor, cx| {
            editor.create_decorations_collection(Vec::new(), cx)
        });
        let mut view = Self {
            app,
            min_level: LogLevel::Debug,
            auto_scroll: true,
            editor,
            decorations,
            document_revision: None,
            entry_offsets: Vec::new(),
        };
        view.sync_document(window, cx);
        view
    }

    fn log_revision(&self, cx: &App) -> LogDocumentRevision {
        LogDocumentRevision {
            newest: self.app.read(cx).logs.back().map(|entry| entry.id),
            min_level: self.min_level,
            dark: nyan_palette(cx).dark,
        }
    }

    fn sync_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let revision = self.log_revision(cx);
        if self.document_revision == Some(revision) {
            return;
        }

        let p = nyan_palette(cx);
        let mut text = String::new();
        let mut decorations = Vec::new();
        let mut offsets = Vec::new();
        for entry in self
            .app
            .read(cx)
            .logs
            .iter()
            .filter(|e| e.level >= self.min_level)
        {
            let start = text.len();
            offsets.push((entry.id, start));
            let (level, color) = match entry.level {
                LogLevel::Debug => ("DEBUG", p.on_surface_variant.opacity(0.75)),
                LogLevel::Info => ("INFO", p.primary),
                LogLevel::Warning => ("WARN", p.warning),
                LogLevel::Error => ("ERROR", p.error),
            };
            let _ = write!(text, "{}  ", entry.timestamp.format("%H:%M:%S"));
            let level_start = text.len();
            let _ = writeln!(
                text,
                "{level:<5}  {}",
                entry.message.replace("\r\n", "\n").replace('\r', "\n")
            );
            decorations.push(TextDecoration::new(
                start..start + 8,
                HighlightStyle {
                    color: Some(p.on_surface_variant.opacity(0.65)),
                    ..Default::default()
                },
            ));
            let color_end = if entry.level == LogLevel::Error {
                text.len() - 1
            } else {
                level_start + level.len()
            };
            decorations.push(TextDecoration::new(
                level_start..color_end,
                HighlightStyle {
                    color: Some(color),
                    ..Default::default()
                },
            ));
        }

        let same_filter = self
            .document_revision
            .is_some_and(|old| old.min_level == self.min_level);
        let removed_bytes = if same_filter {
            offsets.first().and_then(|(first, _)| {
                self.entry_offsets
                    .iter()
                    .find(|(id, _)| id == first)
                    .map(|(_, offset)| *offset)
            })
        } else {
            None
        };
        self.editor.update(cx, |editor, cx| {
            let selection = editor.selected_range();
            let reversed = editor.is_selection_reversed();
            let scroll = editor.scroll_offset();
            editor.set_value(text, window, cx);
            if let Some(removed) = removed_bytes {
                let retained =
                    selection.start.saturating_sub(removed)..selection.end.saturating_sub(removed);
                editor.set_selected_range_with_direction(retained, reversed, cx);
                editor.set_scroll_offset(scroll, cx);
            }
            if self.auto_scroll && (selection.is_empty() || removed_bytes.is_none()) {
                // The editor clamps the deferred offset against the new document height.
                editor.set_scroll_y_f64(-f64::from(f32::MAX), cx);
            }
        });
        self.decorations.set(decorations, cx);
        self.entry_offsets = offsets;
        self.document_revision = Some(revision);
        cx.notify();
    }
}

impl Render for LogsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.document_revision != Some(self.log_revision(cx)) {
            let view = cx.entity().downgrade();
            window.defer(cx, move |window, cx| {
                let _ = view.update(cx, |view, cx| view.sync_document(window, cx));
            });
        }
        let p = nyan_palette(cx);
        let state = self.app.read(cx);
        let core_running = state.core_state == CoreState::Running;
        let total_logs = state.logs.len();
        let count = self.entry_offsets.len();

        let filter_ix = match self.min_level {
            LogLevel::Debug => 0,
            LogLevel::Info => 1,
            LogLevel::Warning => 2,
            LogLevel::Error => 3,
        };

        let subtitle = if core_running {
            "Mihomo 核心与 Nyan-Q 的运行记录。"
        } else {
            "Mihomo 核心与应用运行记录 · 最多保留 3000 条"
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
                    .gap_2p5()
                    .child(
                        div()
                            .text_size(rems(0.9375))
                            .font_semibold()
                            .text_color(p.on_surface)
                            .child("运行日志"),
                    )
                    .child(div().w(px(360.)).child(m3_segmented(
                        "logs-level-filter",
                        &["全部", "信息", "警告", "错误"],
                        filter_ix,
                        true,
                        move |ix, window, cx| {
                            view_ent.update(cx, |this, cx| {
                                this.min_level = match ix {
                                    1 => LogLevel::Info,
                                    2 => LogLevel::Warning,
                                    3 => LogLevel::Error,
                                    _ => LogLevel::Debug,
                                };
                                this.sync_document(window, cx);
                            });
                        },
                        cx,
                    ))),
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
                            .large()
                            .accessibility_label("自动滚动")
                            .checked(self.auto_scroll)
                            .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                this.auto_scroll = *checked;
                                if *checked {
                                    this.editor.update(cx, |editor, cx| {
                                        editor.set_scroll_y_f64(-f64::from(f32::MAX), cx);
                                    });
                                }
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
                                let _ =
                                    nyanq_core::update_checker::UpdateChecker::reveal_in_explorer(
                                        &target,
                                    );
                            }),
                    ),
            );

        let log_body = if count == 0 {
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
                    cx,
                ))
                .into_any_element()
        } else {
            div()
                .id("logs-content")
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .overflow_hidden()
                .child(
                    Editor::new(&self.editor)
                        .readonly(true)
                        .appearance(false)
                        .bordered(false)
                        .text_xs()
                        .line_height(px(LOG_ROW_HEIGHT))
                        .text_color(p.on_surface)
                        .aria_label("运行日志")
                        .h_full(),
                )
                .into_any_element()
        };

        workspace_page()
            .child(page_header("日志", subtitle, [], cx))
            .child(
                workspace_list_card(cx)
                    .pb(px(13.))
                    .child(toolbar)
                    .child(hairline(cx))
                    .child(log_body),
            )
    }
}
