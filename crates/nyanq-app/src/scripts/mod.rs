pub mod dialogs;

use crate::scripts::dialogs::{
    open_script_bindings_dialog, open_script_history_dialog, open_script_logs_dialog,
    open_script_name_dialog, open_script_settings_dialog, open_script_test_dialog,
    open_script_url_dialog,
};
use crate::state::AppState;
use crate::theme::nyan_palette;
use crate::ui::{
    PillTone, card, empty_state, m3_danger_icon_btn, m3_icon_badge, m3_icon_btn, m3_outlined_btn,
    m3_pill, page_header, workspace_page,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    Disableable as _, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _,
    PathPromptOptions, Render, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _,
    px, rems,
};
use nyanq_core::formatters::{format_relative_time, format_update_interval, mask_secret_url};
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
        let p = nyan_palette(cx);
        let state = self.app.read(cx);
        let busy = state.script_busy;
        let scripts: Vec<ScriptMetadata> = state.scripts.sorted_scripts();
        let total = scripts.len();
        let enabled_count = scripts.iter().filter(|s| s.enabled).count();
        let remote_count = scripts.iter().filter(|s| s.is_remote()).count();

        let app_settings = self.app.clone();
        let app_preview = self.app.clone();
        let app_url = self.app.clone();
        let app_new = self.app.clone();
        let view_weak = cx.entity().downgrade();

        let mut actions = Vec::new();
        if busy {
            actions.push(m3_pill("正在检查更新", PillTone::Warning, true, cx).into_any_element());
        }
        actions.push(
            m3_icon_btn(
                "scripts-engine-settings",
                IconName::SlidersHorizontal,
                "脚本引擎设置",
            )
            .on_click(move |_, window, cx| {
                open_script_settings_dialog(app_settings.clone(), window, cx);
            })
            .into_any_element(),
        );
        actions.push(
            m3_outlined_btn("scripts-preview-final")
                .h_10()
                .px_3p5()
                .icon(IconName::Eye)
                .label("预览最终配置")
                .on_click(move |_, window, cx| {
                    open_script_test_dialog(app_preview.clone(), None, window, cx);
                })
                .into_any_element(),
        );
        actions.push(
            m3_outlined_btn("scripts-import-file")
                .h_10()
                .px_3p5()
                .icon(IconName::FileUp)
                .label("导入文件")
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| this.trigger_import_file(cx)))
                .into_any_element(),
        );
        actions.push(
            m3_outlined_btn("scripts-import-url")
                .h_10()
                .px_3p5()
                .icon(IconName::Link)
                .label("导入 URL")
                .disabled(busy)
                .on_click(move |_, window, cx| {
                    open_script_url_dialog(app_url.clone(), window, cx);
                })
                .into_any_element(),
        );
        actions.push(
            Button::new("scripts-new")
                .primary()
                .h_10()
                .px_4()
                .icon(IconName::Plus)
                .label("新建脚本")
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

        let summary_row = h_flex()
            .w_full()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .px_0p5()
            .line_height(px(15.))
            .child(
                div()
                    .text_size(rems(0.6875))
                    .text_color(p.on_surface_variant)
                    .child(format!(
                        "{total} 个脚本 · {enabled_count} 个已启用 · {remote_count} 个远程"
                    )),
            )
            .child(
                div()
                    .text_size(rems(0.6875))
                    .text_color(p.on_surface_variant)
                    .child("全局脚本先执行，随后执行订阅专属脚本"),
            );

        let body = if scripts.is_empty() {
            let app_e = self.app.clone();
            let vw_e = cx.entity().downgrade();
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(empty_state(
                    IconName::Code,
                    "还没有配置覆写脚本",
                    "使用 JavaScript 函数 main(config, profileName) 在 QuickJS 沙盒中动态调整节点、规则与 DNS",
                    Some(
                        Button::new("scripts-empty-new")
                            .primary()
                            .h_10()
                            .px_5()
                            .icon(IconName::Plus)
                            .label("新建脚本")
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
                    cx,
                ))
                .into_any_element()
        } else {
            let mut cards = Vec::with_capacity(total);
            for (ix, meta) in scripts.into_iter().enumerate() {
                cards.push(
                    self.render_script_card(meta, ix, total, busy, cx)
                        .into_any_element(),
                );
            }
            v_flex()
                .id("scripts-list-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .gap_3()
                .pt_0p5()
                .pr_1()
                .pb_1p5()
                .children(cards)
                .into_any_element()
        };

        workspace_page()
            .child(page_header("脚本", "", actions, cx))
            .child(summary_row)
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
        let p = nyan_palette(cx);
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
                    .filter(|pr| !s.scripts.is_bound_to_profile(&sid, &pr.id))
                    .count();
                if excluded == 0 {
                    "关联：全局".to_string()
                } else {
                    format!("关联：全局（排除 {excluded} 个订阅）")
                }
            } else {
                let bound = profiles
                    .iter()
                    .filter(|pr| s.scripts.is_bound_to_profile(&sid, &pr.id))
                    .count();
                format!("关联：{bound} 个订阅")
            }
        };

        let source_line = if is_remote && !meta.url.is_empty() {
            mask_secret_url(&meta.url)
        } else if !meta.source_path.is_empty() {
            format!("本地文件 · {}", meta.source_path)
        } else {
            "在 Nyan-Q 中创建".to_string()
        };

        let mut meta_parts = vec![
            format!("顺序 {}", meta.order),
            binding_summary,
            format!("SHA-256 {sha_short}"),
            format!("更新 {}", format_relative_time(meta.updated_at)),
        ];
        if is_remote {
            if meta.auto_update {
                meta_parts.push(format!(
                    "自动更新 · {}",
                    format_update_interval(meta.update_interval_hours)
                ));
            } else {
                meta_parts.push("自动更新关闭".to_string());
            }
        }

        // Qt ScriptCard M3Pill tones: Pinned=Success, Trusted=Primary, Untrusted=Warning+dot, PinMismatch=Danger+dot
        let trust = meta.trust_state();
        let trust_pill = match trust {
            ScriptTrustState::Local => m3_pill(trust.label_zh(), PillTone::Neutral, false, cx),
            ScriptTrustState::Trusted => m3_pill(trust.label_zh(), PillTone::Primary, false, cx),
            ScriptTrustState::Pinned => m3_pill(trust.label_zh(), PillTone::Success, false, cx),
            ScriptTrustState::Untrusted => m3_pill(trust.label_zh(), PillTone::Warning, true, cx),
            ScriptTrustState::PinMismatch => m3_pill(trust.label_zh(), PillTone::Danger, true, cx),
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

        // Qt ScriptCard: Switch + uniform circular 30px icon buttons + dangerOnHover delete
        let mut btn_row = h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(3.))
            .child(
                Switch::new(SharedString::from(format!("script-enable-{sid}")))
                    .large()
                    .accessibility_label(format!("启用脚本 {sname}"))
                    .checked(meta.enabled)
                    .on_change(move |checked, _, cx| {
                        app_toggle.update(cx, |s, cx| s.set_script_enabled(&sid_t, *checked, cx));
                    }),
            )
            .child(
                m3_icon_btn(
                    SharedString::from(format!("script-up-{sid}")),
                    IconName::ChevronUp,
                    "上移执行顺序",
                )
                .small()
                .w(px(30.))
                .h(px(30.))
                .disabled(ix == 0)
                .on_click(move |_, _, cx| {
                    app_up.update(cx, |s, cx| s.move_script(&sid_u, -1, cx));
                }),
            )
            .child(
                m3_icon_btn(
                    SharedString::from(format!("script-down-{sid}")),
                    IconName::ChevronDown,
                    "下移执行顺序",
                )
                .small()
                .w(px(30.))
                .h(px(30.))
                .disabled(ix + 1 >= total)
                .on_click(move |_, _, cx| {
                    app_down.update(cx, |s, cx| s.move_script(&sid_d, 1, cx));
                }),
            )
            .child(
                m3_icon_btn(
                    SharedString::from(format!("script-test-{sid}")),
                    IconName::Play,
                    "测试脚本",
                )
                .small()
                .w(px(30.))
                .h(px(30.))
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
                m3_icon_btn(
                    SharedString::from(format!("script-bind-{sid}")),
                    IconName::Link,
                    "关联订阅",
                )
                .small()
                .w(px(30.))
                .h(px(30.))
                .on_click(move |_, window, cx| {
                    open_script_bindings_dialog(app_bind.clone(), sid_bind.clone(), window, cx);
                }),
            );

        if is_remote {
            btn_row = btn_row.child(
                m3_icon_btn(
                    SharedString::from(format!("script-check-remote-{sid}")),
                    IconName::RefreshCw,
                    "检查远程更新",
                )
                .small()
                .w(px(30.))
                .h(px(30.))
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
                m3_icon_btn(
                    SharedString::from(format!("script-history-{sid}")),
                    IconName::RotateCcw,
                    "历史版本",
                )
                .small()
                .w(px(30.))
                .h(px(30.))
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
                m3_icon_btn(
                    SharedString::from(format!("script-logs-{sid}")),
                    IconName::SquareTerminal,
                    "运行日志",
                )
                .small()
                .w(px(30.))
                .h(px(30.))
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
                m3_icon_btn(
                    SharedString::from(format!("script-edit-{sid}")),
                    IconName::Pencil,
                    "编辑脚本",
                )
                .small()
                .w(px(30.))
                .h(px(30.))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(ScriptsEvent::OpenScriptEditor(sid_edit.clone()));
                })),
            )
            .child(
                m3_danger_icon_btn(
                    SharedString::from(format!("script-delete-{sid}")),
                    IconName::Trash,
                    "删除脚本",
                    cx,
                )
                .small()
                .w(px(30.))
                .h(px(30.))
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

        // Qt ScriptCard: 3px left primary bar when enabled + 42x42 leading icon badge + 3-line info
        card(cx)
            .relative()
            .w_full()
            .flex_shrink_0()
            .min_h(rems(7.25))
            .pl(px(17.))
            .pr(px(15.))
            .py(px(13.))
            .when(meta.enabled, |el| {
                el.child(
                    div()
                        .absolute()
                        .left(px(2.5))
                        .top(px(24.))
                        .bottom(px(24.))
                        .w(px(3.))
                        .rounded_full()
                        .bg(p.primary),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .flex_grow_1()
                    .items_center()
                    .justify_between()
                    .gap_3p5()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .self_start()
                            .gap_3p5()
                            .child(m3_icon_badge(
                                if is_remote {
                                    IconName::CloudDownload
                                } else {
                                    IconName::Code
                                },
                                2.625,
                                1.3,
                                10.0,
                                cx,
                            ))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_2p5()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap(px(7.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(rems(0.9375))
                                                    .font_semibold()
                                                    .text_color(p.on_surface)
                                                    .truncate()
                                                    .child(sname),
                                            )
                                            .child(
                                                m3_pill(
                                                    if is_remote { "远程" } else { "本地" },
                                                    if is_remote {
                                                        PillTone::Info
                                                    } else {
                                                        PillTone::Neutral
                                                    },
                                                    false,
                                                    cx,
                                                )
                                                .flex_shrink_0(),
                                            )
                                            .child(trust_pill.flex_shrink_0())
                                            .when(!meta.enabled, |el| {
                                                el.child(
                                                    m3_pill("已停用", PillTone::Neutral, false, cx)
                                                        .flex_shrink_0(),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .line_height(px(15.))
                                            .text_color(p.on_surface_variant)
                                            .truncate()
                                            .child(source_line),
                                    )
                                    .child(
                                        div()
                                            .text_size(rems(0.6875))
                                            .line_height(px(14.))
                                            .text_color(p.on_surface_variant)
                                            .truncate()
                                            .child(meta_parts.join("　")),
                                    )
                                    .when(!meta.last_error.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .text_size(rems(0.6875))
                                                .text_color(p.error)
                                                .truncate()
                                                .child(format!("上次错误：{}", meta.last_error)),
                                        )
                                    }),
                            ),
                    )
                    .child(btn_row),
            )
    }
}
