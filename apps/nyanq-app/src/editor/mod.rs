use crate::scripts::dialogs::{
    open_script_bindings_dialog, open_script_history_dialog, open_script_logs_dialog,
    open_script_test_dialog,
};
use crate::state::AppState;
use crate::theme::nyan_palette;
use crate::ui::{PillTone, hairline, m3_icon_btn, m3_pill, m3_text_btn};
use anyhow::Result;
use gpui_kit::assets::IconName;
use gpui_kit::base::input::{Diagnostic as BaseDiagnostic, DiagnosticSeverity as BaseSeverity};
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{
    CompletionProvider, Editor, EditorState, GutterStyle, Input, InputEvent, InputState, Position,
    Rope, RopeExt as _, Search, TabSize,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render, Styled as _,
    Subscription, Task, Window, actions, div, prelude::FluentBuilder as _, px, rems,
};
use lsp_types::{
    CompletionContext, CompletionItem as LspCompletionItem, CompletionItemKind, CompletionResponse,
    Documentation,
};
use nyanq_core::formatters::{format_relative_time, mask_secret_url};
use nyanq_lang::{
    CompletionKind, CompletionRequest, Diagnostic, DiagnosticSeverity, LanguageProvider,
    LanguageRegistry,
};
use nyanq_scripting::types::ScriptTrustState;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

actions!(
    nyanq_editor,
    [
        SaveDocument,
        FormatDocument,
        ToggleComment,
        FindInDocument,
        CloseEditor,
    ]
);

pub fn bind_editor_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-s", SaveDocument, Some("NyanEditor")),
        KeyBinding::new("shift-alt-f", FormatDocument, Some("NyanEditor")),
        KeyBinding::new("ctrl-/", ToggleComment, Some("NyanEditor")),
        KeyBinding::new("ctrl-f", FindInDocument, Some("NyanEditor")),
        KeyBinding::new("ctrl-w", CloseEditor, Some("NyanEditor")),
    ]);
}

#[derive(Debug, Clone)]
pub enum EditorEvent {
    Closed,
}

/// Bridges `nyanq_lang::LanguageProvider` into GPUI Kit's LSP completion popup.
struct NyanCompletionProvider {
    provider: Arc<dyn LanguageProvider>,
}

impl CompletionProvider for NyanCompletionProvider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _trigger: CompletionContext,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let full = text.to_string();
        let offset = offset.min(full.len());
        let items = self.provider.completions(&CompletionRequest {
            text: &full,
            byte_offset: offset,
        });
        let lsp_items: Vec<LspCompletionItem> = items
            .into_iter()
            .map(|it| LspCompletionItem {
                label: it.label,
                kind: Some(match it.kind {
                    CompletionKind::Keyword => CompletionItemKind::KEYWORD,
                    CompletionKind::Property => CompletionItemKind::PROPERTY,
                    CompletionKind::Value => CompletionItemKind::VALUE,
                    CompletionKind::Function => CompletionItemKind::FUNCTION,
                    CompletionKind::Snippet => CompletionItemKind::SNIPPET,
                    CompletionKind::Text => CompletionItemKind::TEXT,
                }),
                detail: if it.detail.is_empty() {
                    None
                } else {
                    Some(it.detail)
                },
                documentation: if it.documentation.is_empty() {
                    None
                } else {
                    Some(Documentation::String(it.documentation))
                },
                insert_text: Some(it.insert_text),
                ..Default::default()
            })
            .collect();
        Task::ready(Ok(CompletionResponse::Array(lsp_items)))
    }

    fn is_completion_trigger(&self, _offset: usize, new_text: &str, _cx: &mut App) -> bool {
        matches!(new_text, "." | ":" | "-" | "," | " ")
            || new_text
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
    }
}

fn push_diagnostics_to_editor(
    editor: &Entity<EditorState>,
    diagnostics: &[Diagnostic],
    cx: &mut App,
) {
    editor.update(cx, |st, cx| {
        let rope = st.text().clone();
        if let Some(set) = st.diagnostics_mut() {
            set.reset(&rope);
            for d in diagnostics {
                let start = Position::new(d.line as u32, d.column as u32);
                let end = Position::new(d.line as u32, (d.column + d.length.max(1)) as u32);
                let sev = match d.severity {
                    DiagnosticSeverity::Error => BaseSeverity::Error,
                    DiagnosticSeverity::Warning => BaseSeverity::Warning,
                    DiagnosticSeverity::Information => BaseSeverity::Info,
                    DiagnosticSeverity::Hint => BaseSeverity::Hint,
                };
                let mut item = BaseDiagnostic::new(start..end, d.message.clone())
                    .with_severity(sev)
                    .with_source(d.source.clone());
                if !d.code.is_empty() {
                    item = item.with_code(d.code.clone());
                }
                set.push(item);
            }
        }
        cx.notify();
    });
}

fn toggle_line_comment(
    editor: &Entity<EditorState>,
    comment_prefix: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let (cur_pos, full) = {
        let st = editor.read(cx);
        (st.cursor_position(), st.value().to_string())
    };
    let line_idx = cur_pos.line as usize;
    let mut lines: Vec<String> = full.split('\n').map(|s| s.to_string()).collect();
    if line_idx >= lines.len() {
        return;
    }
    let line = &lines[line_idx];
    let trimmed_start = line.trim_start();
    let indent_len = line.len() - trimmed_start.len();
    let indent = &line[..indent_len];
    let prefix_with_space = format!("{comment_prefix} ");
    let updated = if let Some(rest) = trimmed_start.strip_prefix(&prefix_with_space) {
        format!("{indent}{rest}")
    } else if let Some(rest) = trimmed_start.strip_prefix(comment_prefix) {
        format!("{indent}{rest}")
    } else {
        format!("{indent}{prefix_with_space}{trimmed_start}")
    };
    lines[line_idx] = updated;
    let joined = lines.join("\n");
    editor.update(cx, |st, cx| {
        st.set_value(joined, window, cx);
        st.set_cursor_position(Position::new(cur_pos.line, cur_pos.character), window, cx);
    });
}

fn build_editor_state(
    lang_id: &'static str,
    initial_text: String,
    provider: Arc<dyn LanguageProvider>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<EditorState> {
    cx.new(|cx| {
        let mut st = EditorState::new(window, cx)
            .language(lang_id)
            .searchable(true)
            .tab_size(TabSize {
                tab_size: 2,
                hard_tabs: false,
            });
        st.set_value(initial_text, window, cx);
        st.lsp_mut().completion_provider = Some(Rc::new(NyanCompletionProvider { provider }));
        st
    })
}

fn render_status_bar(
    editor: &Entity<EditorState>,
    diagnostics: &[Diagnostic],
    lang_display: &'static str,
    cx: &App,
) -> impl IntoElement {
    let p = nyan_palette(cx);
    let st = editor.read(cx);
    let pos = st.cursor_position();
    let rope = st.text();
    let line_count = rope.lines_len().max(1);
    let char_count = rope.len_chars();

    let errors = diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .count();
    let warnings = diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Warning)
        .count();
    let (diag_text, diag_color) = if errors > 0 && warnings > 0 {
        (format!("{errors} 错误 · {warnings} 警告"), p.error)
    } else if errors > 0 {
        (format!("{errors} 错误"), p.error)
    } else if warnings > 0 {
        (format!("{warnings} 警告"), p.warning)
    } else {
        ("无诊断".to_string(), p.on_surface_variant)
    };
    let first_msg = diagnostics
        .first()
        .map(|d| format!("第 {} 行：{}", d.line + 1, d.message));

    // Qt EditorChrome(None): 28px surfaceContainer status bar, clean micro text
    h_flex()
        .w_full()
        .h(px(28.))
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .gap_4()
        .px_4()
        .bg(p.surface_container)
        .border_t_1()
        .border_color(p.outline_variant)
        .text_size(rems(0.6875))
        .text_color(p.on_surface_variant)
        .child(
            h_flex()
                .items_center()
                .gap_3p5()
                .min_w_0()
                .child(format!("行 {}，列 {}", pos.line + 1, pos.character + 1))
                .child(format!("{line_count} 行 · {char_count} 字符"))
                .child(
                    div()
                        .font_semibold()
                        .text_color(diag_color)
                        .child(diag_text),
                )
                .when_some(first_msg, |el, msg| {
                    el.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(if errors > 0 { p.error } else { p.warning })
                            .child(msg),
                    )
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .child(format!("UTF-8 · LF · {lang_display}")),
        )
}

// =============================================================================
// Full-Window YAML Config Editor
// =============================================================================

pub struct ConfigEditorView {
    app: Entity<AppState>,
    profile_id: String,
    provider: Arc<dyn LanguageProvider>,
    editor: Entity<EditorState>,
    name_input: Entity<InputState>,
    interval_input: Entity<InputState>,
    auto_update_enabled: bool,
    saved_content: String,
    dirty: bool,
    diagnostics: Vec<Diagnostic>,
    feedback: Option<(bool, String)>,
    focus_handle: FocusHandle,
    _diag_task: Task<()>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<EditorEvent> for ConfigEditorView {}

impl Focusable for ConfigEditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ConfigEditorView {
    pub fn new(
        app: Entity<AppState>,
        profile_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let reg = LanguageRegistry::new();
        let provider = reg.provider_by_id("yaml").expect("yaml language provider");

        let (initial_content, profile_name, interval_hours) = {
            let s = app.read(cx);
            let content = s
                .profiles
                .read_config_content(&profile_id)
                .unwrap_or_default();
            let p = s.profiles.find(&profile_id);
            (
                content,
                p.map(|x| x.name.clone()).unwrap_or_default(),
                p.map(|x| x.update_interval_hours).unwrap_or(0),
            )
        };

        let editor = build_editor_state(
            "yaml",
            initial_content.clone(),
            provider.clone(),
            window,
            cx,
        );
        let name_input = cx.new(|cx| InputState::new(window, cx).default_value(profile_name));
        let interval_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("小时")
                .default_value(if interval_hours == 0 {
                    "24".to_string()
                } else {
                    interval_hours.to_string()
                })
        });

        let initial_diags = provider.diagnose(&initial_content);
        push_diagnostics_to_editor(&editor, &initial_diags, cx);

        let sub_ed = cx.subscribe(&editor, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let current = this.editor.read(cx).value().to_string();
                this.dirty = current != this.saved_content;
                this.schedule_diagnostics(cx);
                cx.notify();
            }
        });
        let sub_app = cx.observe(&app, |_, _, cx| cx.notify());

        Self {
            app,
            profile_id,
            provider,
            editor,
            name_input,
            interval_input,
            auto_update_enabled: interval_hours > 0,
            saved_content: initial_content,
            dirty: false,
            diagnostics: initial_diags,
            feedback: None,
            focus_handle: cx.focus_handle(),
            _diag_task: Task::ready(()),
            _subs: vec![sub_ed, sub_app],
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn schedule_diagnostics(&mut self, cx: &mut Context<Self>) {
        let provider = self.provider.clone();
        let text = self.editor.read(cx).value().to_string();
        let editor = self.editor.clone();
        self._diag_task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(220))
                .await;
            let diags: Vec<Diagnostic> = cx
                .background_spawn(async move { provider.diagnose(&text) })
                .await;
            let _ = this.update(cx, |view, cx| {
                push_diagnostics_to_editor(&editor, &diags, cx);
                view.diagnostics = diags;
                cx.notify();
            });
        });
    }

    fn save(&mut self, cx: &mut Context<Self>) -> bool {
        let content = self.editor.read(cx).value().to_string();
        let res = self.app.update(cx, |s, cx| {
            s.save_profile_content(&self.profile_id, &content, cx)
        });
        match res {
            Ok(reloaded) => {
                self.saved_content = content;
                self.dirty = false;
                self.feedback = Some((
                    true,
                    if reloaded {
                        "配置已保存并触发热重载".to_string()
                    } else {
                        "配置已保存".to_string()
                    },
                ));
                cx.notify();
                true
            }
            Err(e) => {
                self.feedback = Some((false, e));
                cx.notify();
                false
            }
        }
    }

    fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let content = self.saved_content.clone();
        self.editor
            .update(cx, |st, cx| st.set_value(content, window, cx));
        self.dirty = false;
        self.feedback = Some((true, "已还原未保存的更改".to_string()));
        self.schedule_diagnostics(cx);
        cx.notify();
    }

    fn format_doc(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.editor.read(cx).value().to_string();
        let pos = self.editor.read(cx).cursor_position();
        let res = self.provider.format(&current);
        if res.ok {
            self.editor.update(cx, |st, cx| {
                st.set_value(res.text, window, cx);
                st.set_cursor_position(pos, window, cx);
            });
            self.feedback = Some((true, "YAML 已格式化".to_string()));
        } else {
            self.feedback = Some((false, format!("格式化失败：{}", res.error)));
        }
        cx.notify();
    }

    fn rename_now(&mut self, cx: &mut Context<Self>) {
        let name = self.name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.feedback = Some((false, "配置名称不能为空".to_string()));
            cx.notify();
            return;
        }
        match self
            .app
            .update(cx, |s, cx| s.rename_profile(&self.profile_id, &name, cx))
        {
            Ok(_) => self.feedback = Some((true, format!("已重命名为「{name}」"))),
            Err(e) => self.feedback = Some((false, e)),
        }
        cx.notify();
    }

    fn apply_auto_update(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.auto_update_enabled = enabled;
        let hours = if enabled {
            self.interval_input
                .read(cx)
                .value()
                .trim()
                .parse::<u32>()
                .unwrap_or(24)
                .clamp(1, 720)
        } else {
            0
        };
        match self.app.update(cx, |s, cx| {
            s.set_profile_update_interval(&self.profile_id, hours, cx)
        }) {
            Ok(_) => {
                self.feedback = Some((
                    true,
                    if hours == 0 {
                        "已关闭订阅自动更新".to_string()
                    } else {
                        format!("已设为每 {hours} 小时自动更新")
                    },
                ));
            }
            Err(e) => self.feedback = Some((false, e)),
        }
        cx.notify();
    }

    pub fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dirty {
            cx.emit(EditorEvent::Closed);
            return;
        }
        let view = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let vw = view.clone();
            alert
                .confirm()
                .title("放弃未保存的配置修改？")
                .description("当前 YAML 文件有尚未保存的更改，关闭后修改将会丢失。")
                .ok_text("放弃修改")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("继续编辑")
                .on_ok(move |_, _, cx| {
                    let _ = vw.update(cx, |v, cx| {
                        v.dirty = false;
                        cx.emit(EditorEvent::Closed);
                    });
                    true
                })
        });
    }
}

impl Render for ConfigEditorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = nyan_palette(cx);
        let profile = self.app.read(cx).profiles.find(&self.profile_id).cloned();
        let file_name = profile
            .as_ref()
            .map(|pr| pr.file_name.clone())
            .unwrap_or_else(|| "config.yaml".to_string());
        let is_remote = profile.as_ref().is_some_and(|pr| pr.is_remote());
        let is_active = profile.as_ref().is_some_and(|pr| pr.active);

        let left_panel = v_flex()
            .w(rems(17.125))
            .flex_shrink_0()
            .h_full()
            .bg(p.surface_container)
            .border_r_1()
            .border_color(p.outline_variant)
            .child(
                v_flex()
                    .id("config-editor-sidebar")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .px_4()
                    .py_3p5()
                    .gap_3p5()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                m3_icon_btn("cfg-ed-back", IconName::ArrowLeft, "返回配置")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.request_close(window, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(rems(0.6875))
                                    .font_medium()
                                    .text_color(p.on_surface_variant)
                                    .child("配置编辑器"),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(Input::new(&self.name_input)),
                                    )
                                    .child(
                                        m3_icon_btn("cfg-ed-rename", IconName::Check, "保存名称")
                                            .small()
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.rename_now(cx)),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .flex_wrap()
                                    .child(m3_pill(
                                        if is_remote { "订阅" } else { "本地" },
                                        if is_remote {
                                            PillTone::Info
                                        } else {
                                            PillTone::Neutral
                                        },
                                        false,
                                        cx,
                                    ))
                                    .when(is_active, |el| {
                                        el.child(m3_pill("使用中", PillTone::Primary, true, cx))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(rems(0.6875))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_color(p.on_surface_variant)
                                    .truncate()
                                    .child(file_name.clone()),
                            ),
                    )
                    .when(is_remote, |el| {
                        el.child(hairline(cx)).child(
                            v_flex()
                                .gap_2()
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(p.on_surface)
                                                .child("定时自动更新"),
                                        )
                                        .child(
                                            Switch::new("cfg-ed-auto-update")
                                                .checked(self.auto_update_enabled)
                                                .on_change(cx.listener(|this, c: &bool, _, cx| {
                                                    this.apply_auto_update(*c, cx);
                                                })),
                                        ),
                                )
                                .when(self.auto_update_enabled, |el2| {
                                    el2.child(
                                        h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div().w_20().child(
                                                    Input::new(&self.interval_input).small(),
                                                ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(p.on_surface_variant)
                                                    .child("小时"),
                                            )
                                            .child(
                                                Button::new("cfg-ed-apply-interval")
                                                    .secondary()
                                                    .small()
                                                    .label("应用")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.apply_auto_update(true, cx);
                                                    })),
                                            ),
                                    )
                                }),
                        )
                    })
                    .child(hairline(cx))
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(
                                Button::new("cfg-ed-save")
                                    .primary()
                                    .h_9()
                                    .w_full()
                                    .icon(IconName::Save)
                                    .label("保存配置")
                                    .disabled(!self.dirty)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save(cx);
                                    })),
                            )
                            .child(
                                m3_text_btn("cfg-ed-revert", cx)
                                    .h_8()
                                    .w_full()
                                    .icon(IconName::Undo2)
                                    .label("还原修改")
                                    .disabled(!self.dirty)
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.revert(window, cx)),
                                    ),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .flex_shrink_0()
                    .px_4()
                    .pb_3p5()
                    .pt_2()
                    .gap_1p5()
                    .when_some(self.feedback.clone(), |el, (ok, msg)| {
                        el.child(
                            div()
                                .text_size(rems(0.6875))
                                .text_color(if ok { p.primary } else { p.error })
                                .child(msg),
                        )
                    })
                    .child(
                        div()
                            .text_size(rems(0.6875))
                            .text_color(p.on_surface_variant)
                            .child("Ctrl+S 保存 · Shift+Alt+F 格式化 · Ctrl+F 查找 · Ctrl+/ 注释"),
                    ),
            );

        let top_bar = h_flex()
            .w_full()
            .h(px(44.))
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .px_4()
            .bg(p.surface_container)
            .border_b_1()
            .border_color(p.outline_variant)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Icon::new(IconName::FileText)
                            .size(rems(1.1))
                            .text_color(p.primary),
                    )
                    .child(
                        div()
                            .text_size(rems(0.8125))
                            .font_semibold()
                            .text_color(p.on_surface)
                            .child(file_name),
                    )
                    .when(self.dirty, |el| {
                        el.child(m3_pill("未保存", PillTone::Warning, true, cx))
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        m3_icon_btn("cfg-ed-search-btn", IconName::Search, "查找替换 (Ctrl+F)")
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.editor.focus_handle(cx).focus(window, cx);
                                window.dispatch_action(Box::new(Search), cx);
                            })),
                    )
                    .child(
                        m3_icon_btn(
                            "cfg-ed-format-btn",
                            IconName::WandSparkles,
                            "格式化 YAML (Shift+Alt+F)",
                        )
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| this.format_doc(window, cx))),
                    )
                    .child(
                        m3_icon_btn("cfg-ed-save-top", IconName::Save, "保存配置 (Ctrl+S)")
                            .small()
                            .disabled(!self.dirty)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save(cx);
                            })),
                    ),
            );

        let gutter_style = GutterStyle::default()
            .with_line_number_color(p.on_surface_variant)
            .with_active_line_number_color(p.primary);

        h_flex()
            .size_full()
            .items_stretch()
            .bg(p.background)
            .key_context("NyanEditor")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SaveDocument, _, cx| {
                this.save(cx);
            }))
            .on_action(cx.listener(|this, _: &FormatDocument, window, cx| {
                this.format_doc(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleComment, window, cx| {
                toggle_line_comment(&this.editor, "#", window, cx);
            }))
            .on_action(cx.listener(|this, _: &FindInDocument, window, cx| {
                this.editor.focus_handle(cx).focus(window, cx);
                window.dispatch_action(Box::new(Search), cx);
            }))
            .on_action(cx.listener(|this, _: &CloseEditor, window, cx| {
                this.request_close(window, cx);
            }))
            .child(left_panel)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(top_bar)
                    .child(
                        div().flex_1().min_h_0().w_full().bg(p.background).child(
                            Editor::new(&self.editor)
                                .gutter_style(gutter_style)
                                .bordered(false)
                                .h_full(),
                        ),
                    )
                    .child(render_status_bar(
                        &self.editor,
                        &self.diagnostics,
                        "YAML",
                        cx,
                    )),
            )
    }
}

// =============================================================================
// Full-Window JavaScript Override Script Editor
// =============================================================================

pub struct ScriptEditorView {
    app: Entity<AppState>,
    script_id: String,
    provider: Arc<dyn LanguageProvider>,
    editor: Entity<EditorState>,
    name_input: Entity<InputState>,
    interval_input: Entity<InputState>,
    sha_input: Entity<InputState>,
    saved_content: String,
    dirty: bool,
    diagnostics: Vec<Diagnostic>,
    feedback: Option<(bool, String)>,
    focus_handle: FocusHandle,
    _diag_task: Task<()>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<EditorEvent> for ScriptEditorView {}

impl Focusable for ScriptEditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ScriptEditorView {
    pub fn new(
        app: Entity<AppState>,
        script_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let reg = LanguageRegistry::new();
        let provider = reg
            .provider_by_id("javascript")
            .expect("javascript language provider");

        let (initial_content, meta) = {
            let s = app.read(cx);
            let content = s.scripts.read_content(&script_id).unwrap_or_default();
            let meta = s.scripts.find(&script_id).cloned();
            (content, meta)
        };

        let editor = build_editor_state(
            "javascript",
            initial_content.clone(),
            provider.clone(),
            window,
            cx,
        );
        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(meta.as_ref().map(|m| m.name.clone()).unwrap_or_default())
        });
        let interval_input = cx.new(|cx| {
            InputState::new(window, cx).default_value(
                meta.as_ref()
                    .map(|m| m.update_interval_hours.to_string())
                    .unwrap_or_else(|| "24".to_string()),
            )
        });
        let sha_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("留空不固定，或填入 64 位 SHA-256")
                .default_value(
                    meta.as_ref()
                        .map(|m| m.expected_sha256.clone())
                        .unwrap_or_default(),
                )
        });

        let initial_diags = provider.diagnose(&initial_content);
        push_diagnostics_to_editor(&editor, &initial_diags, cx);

        let sub_ed = cx.subscribe(&editor, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let current = this.editor.read(cx).value().to_string();
                this.dirty = current != this.saved_content;
                this.schedule_diagnostics(cx);
                cx.notify();
            }
        });
        let sub_app = cx.observe(&app, |_, _, cx| cx.notify());

        Self {
            app,
            script_id,
            provider,
            editor,
            name_input,
            interval_input,
            sha_input,
            saved_content: initial_content,
            dirty: false,
            diagnostics: initial_diags,
            feedback: None,
            focus_handle: cx.focus_handle(),
            _diag_task: Task::ready(()),
            _subs: vec![sub_ed, sub_app],
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn reload_from_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Ok(content) = self.app.read(cx).scripts.read_content(&self.script_id) {
            self.saved_content = content.clone();
            self.editor
                .update(cx, |st, cx| st.set_value(content, window, cx));
            self.dirty = false;
            self.feedback = Some((true, "已加载回滚后的脚本内容".to_string()));
            self.schedule_diagnostics(cx);
            cx.notify();
        }
    }

    fn schedule_diagnostics(&mut self, cx: &mut Context<Self>) {
        let provider = self.provider.clone();
        let text = self.editor.read(cx).value().to_string();
        let editor = self.editor.clone();
        self._diag_task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(220))
                .await;
            let diags: Vec<Diagnostic> = cx
                .background_spawn(async move { provider.diagnose(&text) })
                .await;
            let _ = this.update(cx, |view, cx| {
                push_diagnostics_to_editor(&editor, &diags, cx);
                view.diagnostics = diags;
                cx.notify();
            });
        });
    }

    fn save(&mut self, cx: &mut Context<Self>) -> bool {
        let content = self.editor.read(cx).value().to_string();
        let res = self.app.update(cx, |s, cx| {
            s.save_script_content(&self.script_id, &content, cx)
        });
        match res {
            Ok(_) => {
                self.saved_content = content;
                self.dirty = false;
                self.feedback = Some((true, "脚本已保存并创建版本快照".to_string()));
                cx.notify();
                true
            }
            Err(e) => {
                self.feedback = Some((false, e));
                cx.notify();
                false
            }
        }
    }

    fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let content = self.saved_content.clone();
        self.editor
            .update(cx, |st, cx| st.set_value(content, window, cx));
        self.dirty = false;
        self.feedback = Some((true, "已还原未保存的更改".to_string()));
        self.schedule_diagnostics(cx);
        cx.notify();
    }

    fn format_doc(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.editor.read(cx).value().to_string();
        let pos = self.editor.read(cx).cursor_position();
        let res = self.provider.format(&current);
        if res.ok {
            self.editor.update(cx, |st, cx| {
                st.set_value(res.text, window, cx);
                st.set_cursor_position(pos, window, cx);
            });
            self.feedback = Some((true, "JavaScript 已格式化".to_string()));
        } else {
            self.feedback = Some((false, format!("格式化失败：{}", res.error)));
        }
        cx.notify();
    }

    fn rename_now(&mut self, cx: &mut Context<Self>) {
        let name = self.name_input.read(cx).value().trim().to_string();
        let res = self.app.update(cx, |s, cx| {
            let r = s.scripts.rename_script(&self.script_id, &name);
            if r.is_ok() {
                cx.notify();
            }
            r
        });
        match res {
            Ok(_) => self.feedback = Some((true, format!("已重命名为「{name}」"))),
            Err(e) => self.feedback = Some((false, e)),
        }
        cx.notify();
    }

    fn apply_remote_meta(&mut self, cx: &mut Context<Self>) {
        let hours = self
            .interval_input
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .unwrap_or(24)
            .clamp(1, 720);
        let sha = self.sha_input.read(cx).value().trim().to_string();
        let res = self.app.update(cx, |s, cx| {
            s.scripts.set_update_interval(&self.script_id, hours)?;
            s.scripts.set_expected_sha256(&self.script_id, &sha)?;
            cx.notify();
            Ok::<(), String>(())
        });
        match res {
            Ok(()) => self.feedback = Some((true, "远程更新与校验设置已更新".to_string())),
            Err(e) => self.feedback = Some((false, e)),
        }
        cx.notify();
    }

    pub fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dirty {
            cx.emit(EditorEvent::Closed);
            return;
        }
        let view = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let vw = view.clone();
            alert
                .confirm()
                .title("放弃未保存的脚本修改？")
                .description("当前脚本有尚未保存的更改，关闭后修改将会丢失。")
                .ok_text("放弃修改")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("继续编辑")
                .on_ok(move |_, _, cx| {
                    let _ = vw.update(cx, |v, cx| {
                        v.dirty = false;
                        cx.emit(EditorEvent::Closed);
                    });
                    true
                })
        });
    }
}

impl Render for ScriptEditorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = nyan_palette(cx);
        let meta = self.app.read(cx).scripts.find(&self.script_id).cloned();
        let is_remote = meta.as_ref().is_some_and(|m| m.is_remote());
        let enabled = meta.as_ref().is_some_and(|m| m.enabled);
        let auto_update = meta.as_ref().is_some_and(|m| m.auto_update);
        let trust = meta
            .as_ref()
            .map(|m| m.trust_state())
            .unwrap_or(ScriptTrustState::Local);
        let sha_short: String = meta
            .as_ref()
            .map(|m| m.client_sha256.chars().take(12).collect())
            .unwrap_or_default();
        let url_masked = meta
            .as_ref()
            .filter(|m| !m.url.is_empty())
            .map(|m| mask_secret_url(&m.url));
        let updated_str = format_relative_time(meta.as_ref().and_then(|m| m.updated_at));
        let script_name = meta
            .as_ref()
            .map(|m| m.name.clone())
            .unwrap_or_else(|| "脚本".to_string());
        let busy = self.app.read(cx).script_busy;

        let trust_pill = match trust {
            ScriptTrustState::Local => m3_pill(trust.label_zh(), PillTone::Neutral, false, cx),
            ScriptTrustState::Trusted => m3_pill(trust.label_zh(), PillTone::Primary, false, cx),
            ScriptTrustState::Pinned => m3_pill(trust.label_zh(), PillTone::Success, false, cx),
            ScriptTrustState::Untrusted => m3_pill(trust.label_zh(), PillTone::Warning, true, cx),
            ScriptTrustState::PinMismatch => m3_pill(trust.label_zh(), PillTone::Danger, true, cx),
        };

        let sid = self.script_id.clone();
        let app_enable = self.app.clone();
        let app_auto = self.app.clone();
        let app_test = self.app.clone();
        let app_bind = self.app.clone();
        let app_hist = self.app.clone();
        let app_logs = self.app.clone();
        let app_remote = self.app.clone();
        let view_weak = cx.entity().downgrade();

        let left_panel = v_flex()
            .w(rems(18.25))
            .flex_shrink_0()
            .h_full()
            .bg(p.surface_container)
            .border_r_1()
            .border_color(p.outline_variant)
            .child(
                v_flex()
                    .id("script-editor-sidebar")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .px_4()
                    .py_3p5()
                    .gap_3()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                m3_icon_btn("scr-ed-back", IconName::ArrowLeft, "返回脚本")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.request_close(window, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(rems(0.6875))
                                    .font_medium()
                                    .text_color(p.on_surface_variant)
                                    .child("脚本编辑器"),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(Input::new(&self.name_input)),
                                    )
                                    .child(
                                        m3_icon_btn("scr-ed-rename", IconName::Check, "保存名称")
                                            .small()
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.rename_now(cx)),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .flex_wrap()
                                    .child(m3_pill(
                                        if is_remote { "远程" } else { "本地" },
                                        if is_remote {
                                            PillTone::Info
                                        } else {
                                            PillTone::Neutral
                                        },
                                        false,
                                        cx,
                                    ))
                                    .child(trust_pill),
                            )
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .text_size(rems(0.6875))
                                    .text_color(p.on_surface_variant)
                                    .child(format!("SHA-256：{sha_short}"))
                                    .child(format!("更新于：{updated_str}"))
                                    .when_some(url_masked, |el, u| {
                                        el.child(div().truncate().child(u))
                                    }),
                            ),
                    )
                    .child(hairline(cx))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(p.on_surface)
                                    .child("启用脚本"),
                            )
                            .child(Switch::new("scr-ed-enable").checked(enabled).on_change({
                                let sid_c = sid.clone();
                                move |c, _, cx| {
                                    app_enable
                                        .update(cx, |s, cx| s.set_script_enabled(&sid_c, *c, cx));
                                }
                            })),
                    )
                    .when(is_remote, |el| {
                        let sid_a = sid.clone();
                        el.child(hairline(cx)).child(
                            v_flex()
                                .gap_2()
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(p.on_surface)
                                                .child("自动检查更新"),
                                        )
                                        .child(
                                            Switch::new("scr-ed-auto-upd")
                                                .checked(auto_update)
                                                .on_change(move |c, _, cx| {
                                                    app_auto.update(cx, |s, cx| {
                                                        let _ =
                                                            s.scripts.set_auto_update(&sid_a, *c);
                                                        cx.notify();
                                                    });
                                                }),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.on_surface_variant)
                                                .child("间隔"),
                                        )
                                        .child(
                                            div()
                                                .w_16()
                                                .child(Input::new(&self.interval_input).small()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.on_surface_variant)
                                                .child("小时"),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(rems(0.6875))
                                                .text_color(p.on_surface_variant)
                                                .child("预期 SHA-256（可选固定）"),
                                        )
                                        .child(Input::new(&self.sha_input).small()),
                                )
                                .child(
                                    Button::new("scr-ed-apply-remote")
                                        .secondary()
                                        .small()
                                        .label("应用远程设置")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.apply_remote_meta(cx)
                                            }),
                                        ),
                                ),
                        )
                    })
                    .child(hairline(cx))
                    .child(
                        // Qt ScriptEditor: full-width vertical button stack (Filled, Text, Tonal, Text...)
                        v_flex()
                            .gap_1p5()
                            .child(
                                Button::new("scr-ed-save")
                                    .primary()
                                    .h_9()
                                    .w_full()
                                    .icon(IconName::Save)
                                    .label("保存脚本")
                                    .disabled(!self.dirty)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save(cx);
                                    })),
                            )
                            .child(
                                m3_text_btn("scr-ed-revert", cx)
                                    .h_8()
                                    .w_full()
                                    .icon(IconName::Undo2)
                                    .label("还原修改")
                                    .disabled(!self.dirty)
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.revert(window, cx)),
                                    ),
                            )
                            .child(
                                Button::new("scr-ed-test")
                                    .secondary()
                                    .h_8()
                                    .w_full()
                                    .icon(IconName::Play)
                                    .label("测试脚本")
                                    .on_click({
                                        let sid_c = sid.clone();
                                        let name_c = script_name.clone();
                                        let ed = self.editor.clone();
                                        move |_, window, cx| {
                                            let live = ed.read(cx).value().to_string();
                                            open_script_test_dialog(
                                                app_test.clone(),
                                                Some((sid_c.clone(), name_c.clone(), live)),
                                                window,
                                                cx,
                                            );
                                        }
                                    }),
                            )
                            .child(
                                m3_text_btn("scr-ed-bind", cx)
                                    .h_8()
                                    .w_full()
                                    .icon(IconName::Layers)
                                    .label("关联订阅")
                                    .on_click({
                                        let sid_c = sid.clone();
                                        move |_, window, cx| {
                                            open_script_bindings_dialog(
                                                app_bind.clone(),
                                                sid_c.clone(),
                                                window,
                                                cx,
                                            );
                                        }
                                    }),
                            )
                            .child(
                                m3_text_btn("scr-ed-history", cx)
                                    .h_8()
                                    .w_full()
                                    .icon(IconName::RotateCcw)
                                    .label("历史版本")
                                    .on_click({
                                        let sid_c = sid.clone();
                                        let vw = view_weak.clone();
                                        move |_, window, cx| {
                                            let vw2 = vw.clone();
                                            open_script_history_dialog(
                                                app_hist.clone(),
                                                sid_c.clone(),
                                                Some(Rc::new(move |window, cx| {
                                                    let _ = vw2.update(cx, |v, cx| {
                                                        v.reload_from_disk(window, cx);
                                                    });
                                                })),
                                                window,
                                                cx,
                                            );
                                        }
                                    }),
                            )
                            .child(
                                m3_text_btn("scr-ed-logs", cx)
                                    .h_8()
                                    .w_full()
                                    .icon(IconName::Terminal)
                                    .label("运行日志")
                                    .on_click({
                                        let sid_c = sid.clone();
                                        let name_c = script_name.clone();
                                        move |_, window, cx| {
                                            open_script_logs_dialog(
                                                app_logs.clone(),
                                                Some(sid_c.clone()),
                                                Some(name_c.clone()),
                                                window,
                                                cx,
                                            );
                                        }
                                    }),
                            )
                            .when(is_remote, |el| {
                                let sid_r = sid.clone();
                                el.child(
                                    m3_text_btn("scr-ed-check-remote", cx)
                                        .h_8()
                                        .w_full()
                                        .icon(IconName::RefreshCw)
                                        .label("检查更新")
                                        .disabled(busy)
                                        .on_click(move |_, _, cx| {
                                            app_remote.update(cx, |s, cx| {
                                                s.check_script_remote_update(
                                                    sid_r.clone(),
                                                    true,
                                                    cx,
                                                )
                                            });
                                        }),
                                )
                            }),
                    ),
            )
            .child(
                v_flex()
                    .flex_shrink_0()
                    .px_4()
                    .pb_3p5()
                    .pt_2()
                    .gap_1p5()
                    .when_some(self.feedback.clone(), |el, (ok, msg)| {
                        el.child(
                            div()
                                .text_size(rems(0.6875))
                                .text_color(if ok { p.primary } else { p.error })
                                .child(msg),
                        )
                    })
                    .child(
                        div()
                            .text_size(rems(0.6875))
                            .text_color(p.on_surface_variant)
                            .child("Ctrl+S 保存 · Shift+Alt+F 格式化 · Ctrl+F 查找 · Ctrl+/ 注释"),
                    ),
            );

        let top_bar = h_flex()
            .w_full()
            .h(px(44.))
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .px_4()
            .bg(p.surface_container)
            .border_b_1()
            .border_color(p.outline_variant)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Icon::new(IconName::Code)
                            .size(rems(1.1))
                            .text_color(p.primary),
                    )
                    .child(
                        div()
                            .text_size(rems(0.8125))
                            .font_semibold()
                            .text_color(p.on_surface)
                            .child("main(config, profileName)"),
                    )
                    .when(self.dirty, |el| {
                        el.child(m3_pill("未保存", PillTone::Warning, true, cx))
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        m3_icon_btn("scr-ed-search-top", IconName::Search, "查找替换 (Ctrl+F)")
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.editor.focus_handle(cx).focus(window, cx);
                                window.dispatch_action(Box::new(Search), cx);
                            })),
                    )
                    .child(
                        m3_icon_btn(
                            "scr-ed-format-top",
                            IconName::WandSparkles,
                            "格式化 JavaScript (Shift+Alt+F)",
                        )
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| this.format_doc(window, cx))),
                    )
                    .child(
                        m3_icon_btn("scr-ed-save-top", IconName::Save, "保存脚本 (Ctrl+S)")
                            .small()
                            .disabled(!self.dirty)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save(cx);
                            })),
                    ),
            );

        let gutter_style = GutterStyle::default()
            .with_line_number_color(p.on_surface_variant)
            .with_active_line_number_color(p.primary);

        h_flex()
            .size_full()
            .items_stretch()
            .bg(p.background)
            .key_context("NyanEditor")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SaveDocument, _, cx| {
                this.save(cx);
            }))
            .on_action(cx.listener(|this, _: &FormatDocument, window, cx| {
                this.format_doc(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleComment, window, cx| {
                toggle_line_comment(&this.editor, "//", window, cx);
            }))
            .on_action(cx.listener(|this, _: &FindInDocument, window, cx| {
                this.editor.focus_handle(cx).focus(window, cx);
                window.dispatch_action(Box::new(Search), cx);
            }))
            .on_action(cx.listener(|this, _: &CloseEditor, window, cx| {
                this.request_close(window, cx);
            }))
            .child(left_panel)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(top_bar)
                    .child(
                        div().flex_1().min_h_0().w_full().bg(p.background).child(
                            Editor::new(&self.editor)
                                .gutter_style(gutter_style)
                                .bordered(false)
                                .h_full(),
                        ),
                    )
                    .child(render_status_bar(
                        &self.editor,
                        &self.diagnostics,
                        "JavaScript",
                        cx,
                    )),
            )
    }
}
