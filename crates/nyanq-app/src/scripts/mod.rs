pub mod dialogs;

use crate::scripts::dialogs::{
    open_script_bindings_dialog, open_script_history_dialog, open_script_logs_dialog,
    open_script_name_dialog, open_script_settings_dialog, open_script_test_dialog,
    open_script_url_dialog,
};
use crate::state::AppState;
use crate::ui::{card, empty_state, page_header};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::{
    Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _,
    PathPromptOptions, Render, SharedString, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};
use nyanq_core::formatters::format_relative_time;
use nyanq_scripting::types::{ScriptMetadata, ScriptTrustState};

#[derive(Debug, Clone)]
pub enum ScriptsEvent {
    OpenScriptEditor(String),
}

pub struct ScriptsView {
    app: Entity<AppState>,
}

impl EventEmitter<ScriptsEvent> for ScriptsView {}

impl ScriptsView {
    pub fn new(app: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |_, _, cx| cx.notify()).detach();
        Self { app }
    }

    fn trigger_import_file(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择 JavaScript 覆写脚本文件 (.js)".into()),
        });
        let app = self.app.clone();
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                app.update(cx, |s, cx| s.import_script_file(path, cx));
            }
        })
        .detach();
    }
}

impl Render for ScriptsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.app.read(cx);
        let busy = state.script_busy;
        let scripts: Vec<ScriptMetadata> = state.scripts.sorted_scripts();
        let enabled_count = scripts.iter().filter(|s| s.enabled).count();

        let app_settings = self.app.clone();
        let app_preview = self.app.clone();
        let app_url = self.app.clone();
        let app_new = self.app.clone();
        let view_weak = cx.entity().downgrade();

        let mut actions = Vec::new();
        if busy {
            actions.push(Tag::info().small().child("正在拉取远程脚本…").into_any_element());
        }
        actions.push(
            Button::new("scripts-engine-settings")
                .ghost()
                .small()
                .icon(IconName::SlidersHorizontal)
                .tooltip("脚本引擎设置…")
                .on_click(move |_, window, cx| {
                    open_script_settings_dialog(app_settings.clone(), window, cx);
                })
                .into_any_element(),
        );
        actions.push(
            Button::new("scripts-preview-final")
                .secondary()
                .small()
                .icon(IconName::Eye)
                .label("预览最终配置…")
                .on_click(move |_, window, cx| {
                    open_script_test_dialog(app_preview.clone(), None, window, cx);
                })
                .into_any_element(),
        );
        actions.push(
            Button::new("scripts-import-file")
                .secondary()
                .small()
                .icon(IconName::Upload)
                .label("导入文件…")
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| this.trigger_import_file(cx)))
                .into_any_element(),
        );
        actions.push(
            Button::new("scripts-import-url")
                .secondary()
                .small()
                .icon(IconName::Link)
                .label("导入 URL…")
                .disabled(busy)
                .on_click(move |_, window, cx| {
                    open_script_url_dialog(app_url.clone(), window, cx);
                })
                .into_any_element(),
        );
        actions.push(
            Button::new("scripts-new")
                .primary()
                .small()
                .icon(IconName::Plus)
                .label("新建脚本…")
                .on_click(move |_, window, cx| {
                    let vw = view_weak.clone();
                    open_script_name_dialog(
                        app_new.clone(),
                        None,
                        move |id, cx| {
                            let _ = vw.update(cx, |_, cx| {
                                cx.emit(ScriptsEvent::OpenScriptEditor(id));
                            });
                        },
                        window,
                        cx,
                    );
                })
                .into_any_element(),
        );

        let total = scripts.len();
        let body = if scripts.is_empty() {
            let app_e = self.app.clone();
            let vw_e = cx.entity().downgrade();
            card(cx).py_12().child(empty_state(
                IconName::Code,
                "还没有配置覆写脚本",
                "使用 JavaScript 函数 main(config, profileName) 在 QuickJS 沙盒中动态调整节点、规则与 DNS",
                Some(
                    Button::new("scripts-empty-new")
                        .primary()
                        .small()
                        .icon(IconName::Plus)
                        .label("新建第一个脚本…")
                        .on_click(move |_, window, cx| {
                            let vw = vw_e.clone();
                            open_script_name_dialog(
                                app_e.clone(),
                                None,
                                move |id, cx| {
                                    let _ = vw.update(cx, |_, cx| {
                                        cx.emit(ScriptsEvent::OpenScriptEditor(id));
                                    });
                                },
                                window,
                                cx,
                            );
                        })
                        .into_any_element(),
                ),
            ))
        } else {
            let mut cards = Vec::with_capacity(total);
            for (ix, meta) in scripts.into_iter().enumerate() {
                cards.push(
                    self.render_script_card(meta, ix, total, busy, cx)
                        .into_any_element(),
                );
            }
            v_flex().w_full().gap_3().children(cards)
        };

        v_flex()
            .id("scripts-page-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .p_6()
            .gap_4()
            .child(page_header(
                "脚本",
                format!(
                    "共 {} 个脚本 · {} 个已启用 · 按列表顺序依次在 QuickJS 沙盒执行",
                    total, enabled_count
                ),
                actions,
                cx,
            ))
            .child(body)
    }
}

impl ScriptsView {
    fn render_script_card(
        &self,
        meta: ScriptMetadata,
        ix: usize,
        total: usize,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let sid = meta.id.clone();
        let sname = meta.name.clone();
        let is_remote = meta.is_remote();
        let sha_short: String = meta.client_sha256.chars().take(12).collect();

        let binding_summary = {
            let s = self.app.read(cx);
            let profiles = s.profiles.profiles();
            if s.scripts.is_global(&sid) {
                let excluded = profiles
                    .iter()
                    .filter(|p| !s.scripts.is_bound_to_profile(&sid, &p.id))
                    .count();
                if excluded == 0 {
                    "全局生效".to_string()
                } else {
                    format!("全局生效（已排除 {excluded} 个订阅）")
                }
            } else {
                let bound = profiles
                    .iter()
                    .filter(|p| s.scripts.is_bound_to_profile(&sid, &p.id))
                    .count();
                format!("已绑定 {bound} 个订阅")
            }
        };

        let trust = meta.trust_state();
        let trust_tag = match trust {
            ScriptTrustState::Local => Tag::secondary().small().child(trust.label_zh()),
            ScriptTrustState::Trusted | ScriptTrustState::Pinned => {
                Tag::success().small().child(trust.label_zh())
            }
            ScriptTrustState::Untrusted => Tag::warning().small().child(trust.label_zh()),
            ScriptTrustState::PinMismatch => Tag::danger().small().child(trust.label_zh()),
        };

        let app_toggle = self.app.clone();
        let app_up = self.app.clone();
        let app_down = self.app.clone();
        let app_test = self.app.clone();
        let app_bind = self.app.clone();
        let app_remote = self.app.clone();
        let app_hist = self.app.clone();
        let app_logs = self.app.clone();
        let app_del = self.app.clone();

        let sid_t = sid.clone();
        let sid_u = sid.clone();
        let sid_d = sid.clone();
        let sid_test = sid.clone();
        let sname_test = sname.clone();
        let sid_bind = sid.clone();
        let sid_rem = sid.clone();
        let sid_hist = sid.clone();
        let sid_logs = sid.clone();
        let sname_logs = sname.clone();
        let sid_edit = sid.clone();
        let sid_del = sid.clone();
        let sname_del = sname.clone();

        let mut btn_row = h_flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .child(
                Switch::new(SharedString::from(format!("script-enable-{sid}")))
                    .small()
                    .checked(meta.enabled)
                    .on_change(move |checked, _, cx| {
                        app_toggle.update(cx, |s, cx| s.set_script_enabled(&sid_t, *checked, cx));
                    }),
            )
            .child(
                Button::new(SharedString::from(format!("script-up-{sid}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::ArrowUp)
                    .tooltip("上移执行顺序")
                    .disabled(ix == 0)
                    .on_click(move |_, _, cx| {
                        app_up.update(cx, |s, cx| s.move_script(&sid_u, -1, cx));
                    }),
            )
            .child(
                Button::new(SharedString::from(format!("script-down-{sid}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::ArrowDown)
                    .tooltip("下移执行顺序")
                    .disabled(ix + 1 >= total)
                    .on_click(move |_, _, cx| {
                        app_down.update(cx, |s, cx| s.move_script(&sid_d, 1, cx));
                    }),
            )
            .child(
                Button::new(SharedString::from(format!("script-test-{sid}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Play)
                    .tooltip("测试脚本…")
                    .on_click(move |_, window, cx| {
                        let code = app_test
                            .read(cx)
                            .scripts
                            .read_content(&sid_test)
                            .unwrap_or_default();
                        open_script_test_dialog(
                            app_test.clone(),
                            Some((sid_test.clone(), sname_test.clone(), code)),
                            window,
                            cx,
                        );
                    }),
            )
            .child(
                Button::new(SharedString::from(format!("script-bind-{sid}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Layers)
                    .tooltip("关联订阅…")
                    .on_click(move |_, window, cx| {
                        open_script_bindings_dialog(app_bind.clone(), sid_bind.clone(), window, cx);
                    }),
            );

        if is_remote {
            btn_row = btn_row.child(
                Button::new(SharedString::from(format!("script-check-remote-{sid}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::RefreshCw)
                    .tooltip("检查远程更新")
                    .disabled(busy)
                    .on_click(move |_, _, cx| {
                        app_remote.update(cx, |s, cx| {
                            s.check_script_remote_update(sid_rem.clone(), true, cx)
                        });
                    }),
            );
        }

        btn_row = btn_row
            .child(
                Button::new(SharedString::from(format!("script-history-{sid}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::RotateCcw)
                    .tooltip("历史版本…")
                    .on_click(move |_, window, cx| {
                        open_script_history_dialog(
                            app_hist.clone(),
                            sid_hist.clone(),
                            None,
                            window,
                            cx,
                        );
                    }),
            )
            .child(
                Button::new(SharedString::from(format!("script-logs-{sid}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Terminal)
                    .tooltip("运行日志…")
                    .on_click(move |_, window, cx| {
                        open_script_logs_dialog(
                            app_logs.clone(),
                            Some(sid_logs.clone()),
                            Some(sname_logs.clone()),
                            window,
                            cx,
                        );
                    }),
            )
            .child(
                Button::new(SharedString::from(format!("script-edit-{sid}")))
                    .secondary()
                    .small()
                    .icon(IconName::Pencil)
                    .label("编辑")
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ScriptsEvent::OpenScriptEditor(sid_edit.clone()));
                    })),
            )
            .child(
                Button::new(SharedString::from(format!("script-delete-{sid}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Trash)
                    .tooltip("删除脚本…")
                    .on_click(move |_, window, cx| {
                        let app_c = app_del.clone();
                        let sid_c = sid_del.clone();
                        let name_c = sname_del.clone();
                        window.open_alert_dialog(cx, move |alert, _, _| {
                            let app_ok = app_c.clone();
                            let sid_ok = sid_c.clone();
                            alert
                                .confirm()
                                .title(format!("删除脚本「{name_c}」？"))
                                .description("将同时删除该脚本的所有历史版本快照，无法恢复。")
                                .ok_text("删除")
                                .ok_variant(ButtonVariant::Danger)
                                .cancel_text("取消")
                                .on_ok(move |_, _, cx| {
                                    app_ok.update(cx, |s, cx| s.delete_script(&sid_ok, cx));
                                    true
                                })
                        });
                    }),
            );

        card(cx)
            .w_full()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_4()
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
                                            .text_base()
                                            .font_semibold()
                                            .text_color(theme.foreground)
                                            .truncate()
                                            .child(sname),
                                    )
                                    .child(Tag::secondary().small().child(if is_remote {
                                        "远程脚本"
                                    } else {
                                        "本地脚本"
                                    }))
                                    .child(trust_tag)
                                    .when(!meta.enabled, |el| {
                                        el.child(Tag::secondary().small().child("已禁用"))
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .truncate()
                                    .child(format!(
                                        "{binding_summary} · SHA-256 {sha_short} · 更新于 {}",
                                        format_relative_time(meta.updated_at)
                                    )),
                            )
                            .when(!meta.last_error.is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.danger)
                                        .truncate()
                                        .child(format!("上次错误：{}", meta.last_error)),
                                )
                            }),
                    )
                    .child(btn_row),
            )
    }
}
