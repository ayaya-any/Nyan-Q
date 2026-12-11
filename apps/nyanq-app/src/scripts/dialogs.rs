use crate::state::AppState;
use crate::ui::{
    PillTone, hairline, m3_filter_chip, m3_pill, m3_segmented, m3_text_btn, m3_text_danger_btn,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::diff::{Diff, DiffFile, DiffState};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, AsyncApp, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use nyanq_core::formatters::{format_local_datetime, mask_secret_url};
use nyanq_core::types::LogLevel;
use nyanq_core::yaml_doc::DiffKind;
use nyanq_scripting::downloader::is_allowed_script_url;
use nyanq_scripting::pipeline::{PipelineRequest, ScriptPipeline};
use nyanq_scripting::types::{
    PipelineResult, ScriptExecutionLimits, ScriptLogEntry, ScriptLogLevel, ScriptScope,
    ScriptSettings, ScriptStep,
};
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

// =============================================================================
// 1. New Script Name Dialog
// =============================================================================

struct NameDialogState {
    input: Entity<InputState>,
    error: Option<String>,
}

pub fn open_script_name_dialog(
    app: Entity<AppState>,
    bind_only_profile_id: Option<String>,
    on_created: impl Fn(String, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder("例如：规则分流整理"));
    let state = cx.new(|_| NameDialogState {
        input: input.clone(),
        error: None,
    });
    let on_created = Rc::new(on_created);
    let initial_focus = Cell::new(true);

    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            input.focus_handle(cx).focus(window, cx);
        }
        let err = state.read(cx).error.clone();
        let st_ok = state.clone();
        let app_ok = app.clone();
        let bind_pid = bind_only_profile_id.clone();
        let cb = on_created.clone();

        dialog
            .title("新建脚本")
            .width(px(440.))
            .child(
                v_flex()
                    .gap_3()
                    .py_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(if bind_only_profile_id.is_some() {
                                "脚本将自动绑定到所选订阅，创建后立即进入编辑器。"
                            } else {
                                "脚本默认对所有订阅生效，可在关联订阅中调整范围。"
                            }),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_sm().font_medium().child("脚本名称"))
                            .child(Input::new(&input).small()),
                    )
                    .when_some(err, |el, msg| {
                        el.child(div().text_xs().text_color(cx.theme().danger).child(msg))
                    }),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        m3_text_btn("script-new-cancel", cx)
                            .label("取消")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("script-new-submit")
                            .primary()
                            .px_4()
                            .label("创建并编辑")
                            .on_click(move |_, window, cx| {
                                let name = st_ok.read(cx).input.read(cx).value().trim().to_string();
                                if name.is_empty() {
                                    st_ok.update(cx, |s, cx| {
                                        s.error = Some("请输入脚本名称".to_string());
                                        cx.notify();
                                    });
                                    return;
                                }
                                let res = app_ok.update(cx, |s, cx| {
                                    s.create_local_script(&name, bind_pid.as_deref(), cx)
                                });
                                match res {
                                    Ok(meta) => {
                                        window.close_dialog(cx);
                                        cb(meta.id, cx);
                                    }
                                    Err(e) => {
                                        st_ok.update(cx, |s, cx| {
                                            s.error = Some(e);
                                            cx.notify();
                                        });
                                    }
                                }
                            }),
                    ),
            )
    });
}

// =============================================================================
// 2. Import Remote Script URL Dialog (with explicit trust confirmation)
// =============================================================================

struct UrlDialogState {
    name_input: Entity<InputState>,
    url_input: Entity<InputState>,
    trusted: bool,
    error: Option<String>,
}

pub fn open_script_url_dialog(app: Entity<AppState>, window: &mut Window, cx: &mut App) {
    let name_input =
        cx.new(|cx| InputState::new(window, cx).placeholder("留空将自动使用主机名作为脚本名"));
    let url_input =
        cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com/override.js"));
    let state = cx.new(|_| UrlDialogState {
        name_input: name_input.clone(),
        url_input: url_input.clone(),
        trusted: false,
        error: None,
    });
    let initial_focus = Cell::new(true);

    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            url_input.focus_handle(cx).focus(window, cx);
        }
        let st = state.read(cx);
        let trusted = st.trusted;
        let err = st.error.clone();
        let raw_url = st.url_input.read(cx).value().trim().to_string();
        let masked_preview = if raw_url.is_empty() {
            None
        } else {
            Some(mask_secret_url(&raw_url))
        };

        let st_chk = state.clone();
        let st_ok = state.clone();
        let app_ok = app.clone();

        dialog
            .title("导入远程脚本")
            .width(px(520.))
            .child(
                v_flex()
                    .gap_3p5()
                    .py_2()
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_sm().font_medium().child("脚本名称"))
                            .child(Input::new(&name_input).small()),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_sm().font_medium().child("远程脚本 URL（仅支持 HTTPS 或本机回环）"))
                            .child(Input::new(&url_input).small())
                            .when_some(masked_preview, |el, m| {
                                el.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .truncate()
                                        .child(format!("预览：{m}")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .p_3()
                            .rounded(cx.theme().radius)
                            .bg(cx.theme().warning.opacity(0.12))
                            .border_1()
                            .border_color(cx.theme().warning.opacity(0.35))
                            .child(
                                Checkbox::new("script-url-trust-check")
                                    .checked(trusted)
                                    .label("我确认信任此远程脚本来源，并了解脚本可修改代理规则与 DNS 配置")
                                    .on_change(move |checked, _, cx| {
                                        st_chk.update(cx, |s, cx| {
                                            s.trusted = *checked;
                                            cx.notify();
                                        });
                                    }),
                            ),
                    )
                    .when_some(err, |el, msg| {
                        el.child(div().text_xs().text_color(cx.theme().danger).child(msg))
                    }),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        m3_text_btn("script-url-cancel", cx)
                            .label("取消")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("script-url-submit")
                            .primary()
                            .px_4()
                            .label("信任并导入")
                            .disabled(!trusted)
                            .on_click(move |_, window, cx| {
                                let (name, url, ok_trust) = {
                                    let s = st_ok.read(cx);
                                    (
                                        s.name_input.read(cx).value().trim().to_string(),
                                        s.url_input.read(cx).value().trim().to_string(),
                                        s.trusted,
                                    )
                                };
                                if !ok_trust {
                                    return;
                                }
                                if !is_allowed_script_url(&url) {
                                    st_ok.update(cx, |s, cx| {
                                        s.error = Some(
                                            "仅允许 HTTPS 链接或 127.0.0.1 / localhost 本机地址"
                                                .to_string(),
                                        );
                                        cx.notify();
                                    });
                                    return;
                                }
                                app_ok.update(cx, |s, cx| s.import_script_url(name, url, cx));
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

// =============================================================================
// 3. Script Bindings Dialog (Global + per-profile exclusions)
// =============================================================================

struct BindingsDialogState {
    global: bool,
    selected_profiles: HashSet<String>,
}

pub fn open_script_bindings_dialog(
    app: Entity<AppState>,
    script_id: String,
    window: &mut Window,
    cx: &mut App,
) {
    let (script_name, profiles, init_global, init_selected) = {
        let s = app.read(cx);
        let name = s
            .scripts
            .find(&script_id)
            .map(|m| m.name.clone())
            .unwrap_or_else(|| "脚本".to_string());
        let profiles = s.profiles.sorted_profiles();
        let global = s.scripts.is_global(&script_id);
        let selected: HashSet<String> = profiles
            .iter()
            .filter(|p| s.scripts.is_bound_to_profile(&script_id, &p.id))
            .map(|p| p.id.clone())
            .collect();
        (name, profiles, global, selected)
    };

    let state = cx.new(|_| BindingsDialogState {
        global: init_global,
        selected_profiles: init_selected,
    });

    window.open_dialog(cx, move |dialog, _, cx| {
        let st = state.read(cx);
        let global = st.global;
        let selected = st.selected_profiles.clone();
        let st_global = state.clone();
        let st_ok = state.clone();
        let app_ok = app.clone();
        let sid_ok = script_id.clone();

        dialog
            .title(format!("关联订阅 · {script_name}"))
            .width(px(480.))
            .child(
                v_flex()
                    .gap_3()
                    .py_2()
                    .child(
                        Checkbox::new("bindings-global-checkbox")
                            .checked(global)
                            .label("全局生效（默认应用于所有订阅，取消勾选单个订阅可排除）")
                            .on_change(move |checked, _, cx| {
                                st_global.update(cx, |s, cx| {
                                    s.global = *checked;
                                    cx.notify();
                                });
                            }),
                    )
                    .child(hairline(cx))
                    .child(if profiles.is_empty() {
                        div()
                            .py_4()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("当前还没有任何订阅配置")
                            .into_any_element()
                    } else {
                        v_flex()
                            .id("bindings-profiles-list")
                            .max_h(rems(16.0))
                            .overflow_y_scrollbar()
                            .gap_2()
                            .children(profiles.iter().map(|p| {
                                let pid = p.id.clone();
                                let is_on = selected.contains(&pid);
                                let st_item = state.clone();
                                Checkbox::new(SharedString::from(format!("binding-profile-{pid}")))
                                    .checked(is_on)
                                    .label(if p.active {
                                        format!("{}（当前使用中）", p.name)
                                    } else {
                                        p.name.clone()
                                    })
                                    .on_change(move |checked, _, cx| {
                                        st_item.update(cx, |s, cx| {
                                            if *checked {
                                                s.selected_profiles.insert(pid.clone());
                                            } else {
                                                s.selected_profiles.remove(&pid);
                                            }
                                            cx.notify();
                                        });
                                    })
                            }))
                            .into_any_element()
                    }),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        m3_text_btn("bindings-cancel", cx)
                            .label("取消")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("bindings-save")
                            .primary()
                            .px_4()
                            .label("保存关联")
                            .on_click(move |_, window, cx| {
                                let (g, list): (bool, Vec<String>) = {
                                    let s = st_ok.read(cx);
                                    (s.global, s.selected_profiles.iter().cloned().collect())
                                };
                                let res = app_ok.update(cx, |s, cx| {
                                    s.set_script_bindings(&sid_ok, g, &list, cx)
                                });
                                if let Err(e) = res {
                                    app_ok
                                        .update(cx, |s, cx| s.emit_notify(LogLevel::Error, e, cx));
                                }
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

// =============================================================================
// 4. Script Version History & Rollback Dialog
// =============================================================================

struct HistoryDialogState {
    selected_version_id: Option<String>,
    preview_code: String,
}

pub type RollbackCallback = Rc<dyn Fn(&mut Window, &mut App)>;

pub fn open_script_history_dialog(
    app: Entity<AppState>,
    script_id: String,
    on_rolled_back: Option<RollbackCallback>,
    window: &mut Window,
    cx: &mut App,
) {
    let (script_name, versions, first_code) = {
        let s = app.read(cx);
        let Some(meta) = s.scripts.find(&script_id) else {
            return;
        };
        let vers = meta.versions.clone();
        let first_code = vers
            .first()
            .and_then(|v| s.scripts.read_version_content(&script_id, &v.id).ok())
            .unwrap_or_default();
        (meta.name.clone(), vers, first_code)
    };

    let state = cx.new(|_| HistoryDialogState {
        selected_version_id: versions.first().map(|v| v.id.clone()),
        preview_code: first_code,
    });

    window.open_dialog(cx, move |dialog, _, cx| {
        let st = state.read(cx);
        let selected_vid = st.selected_version_id.clone();
        let preview = st.preview_code.clone();
        let current_vid = versions.first().map(|v| v.id.clone());
        let can_rollback = selected_vid.is_some() && selected_vid != current_vid;

        let app_rb = app.clone();
        let sid_rb = script_id.clone();
        let vid_rb = selected_vid.clone();
        let cb_rb = on_rolled_back.clone();

        dialog
            .title(format!("历史版本 · {script_name}"))
            .width(px(760.))
            .child(
                h_flex()
                    .w_full()
                    .h(rems(22.0))
                    .items_stretch()
                    .gap_3()
                    .py_2()
                    .child(
                        v_flex()
                            .id("history-version-list")
                            .w(rems(15.0))
                            .flex_shrink_0()
                            .overflow_y_scrollbar()
                            .gap_1p5()
                            .children(versions.iter().enumerate().map(|(i, v)| {
                                let is_sel = selected_vid.as_deref() == Some(v.id.as_str());
                                let vid = v.id.clone();
                                let sid = script_id.clone();
                                let app_c = app.clone();
                                let st_c = state.clone();
                                v_flex()
                                    .id(SharedString::from(format!("hist-ver-{vid}")))
                                    .p_2p5()
                                    .gap_0p5()
                                    .rounded(cx.theme().radius)
                                    .cursor_pointer()
                                    .border_1()
                                    .border_color(if is_sel {
                                        cx.theme().primary
                                    } else {
                                        cx.theme().border
                                    })
                                    .bg(if is_sel {
                                        cx.theme().primary.opacity(0.14)
                                    } else {
                                        cx.theme().muted.opacity(0.35)
                                    })
                                    .on_click(move |_, _, cx| {
                                        let code = app_c
                                            .read(cx)
                                            .scripts
                                            .read_version_content(&sid, &vid)
                                            .unwrap_or_default();
                                        st_c.update(cx, |s, cx| {
                                            s.selected_version_id = Some(vid.clone());
                                            s.preview_code = code;
                                            cx.notify();
                                        });
                                    })
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .child(div().text_xs().font_semibold().child(
                                                if i == 0 {
                                                    format!("{}（当前）", v.id)
                                                } else {
                                                    v.id.clone()
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_family(
                                                        cx.theme().mono_font_family.clone(),
                                                    )
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(
                                                        v.sha256
                                                            .chars()
                                                            .take(8)
                                                            .collect::<String>(),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .truncate()
                                            .child(if v.note.is_empty() {
                                                "版本快照".to_string()
                                            } else {
                                                v.note.clone()
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format_local_datetime(v.saved_at)),
                                    )
                            })),
                    )
                    .child(
                        v_flex()
                            .id("history-code-preview")
                            .flex_1()
                            .min_w_0()
                            .overflow_scrollbar()
                            .p_3()
                            .rounded(cx.theme().radius)
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_xs()
                            .child(preview),
                    ),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        m3_text_btn("history-close", cx)
                            .label("关闭")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("history-rollback")
                            .secondary()
                            .px_4()
                            .icon(IconName::RotateCcw)
                            .label("回滚到此版本")
                            .disabled(!can_rollback)
                            .on_click(move |_, window, cx| {
                                let Some(vid) = vid_rb.clone() else {
                                    return;
                                };
                                let res =
                                    app_rb.update(cx, |s, cx| s.rollback_script(&sid_rb, &vid, cx));
                                match res {
                                    Ok(_) => {
                                        app_rb.update(cx, |s, cx| {
                                            s.emit_notify(
                                                LogLevel::Info,
                                                format!("已回滚脚本到版本 {vid}"),
                                                cx,
                                            )
                                        });
                                        window.close_dialog(cx);
                                        if let Some(cb) = &cb_rb {
                                            cb(window, cx);
                                        }
                                    }
                                    Err(e) => {
                                        app_rb.update(cx, |s, cx| {
                                            s.emit_notify(LogLevel::Error, e, cx)
                                        });
                                    }
                                }
                            }),
                    ),
            )
    });
}

// =============================================================================
// 5. Script Execution Logs Dialog
// =============================================================================

struct ScriptLogsDialogState {
    entries: Vec<ScriptLogEntry>,
}

pub fn open_script_logs_dialog(
    app: Entity<AppState>,
    script_id: Option<String>,
    script_name: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let entries = filter_script_logs(app.read(cx).scripts.logs(), script_id.as_deref());
    let state = cx.new(|_| ScriptLogsDialogState { entries });
    let title = match script_name {
        Some(n) => format!("脚本运行日志 · {n}"),
        None => "脚本运行日志".to_string(),
    };

    window.open_dialog(cx, move |dialog, _, cx| {
        let entries = state.read(cx).entries.clone();
        let app_ref = app.clone();
        let st_ref = state.clone();
        let sid_ref = script_id.clone();

        let app_clr = app.clone();
        let st_clr = state.clone();

        dialog
            .title(title.clone())
            .width(px(680.))
            .child(
                v_flex()
                    .id("script-logs-body")
                    .h(rems(20.0))
                    .overflow_y_scrollbar()
                    .p_3()
                    .gap_1p5()
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().background)
                    .border_1()
                    .border_color(cx.theme().border)
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_xs()
                    .child(if entries.is_empty() {
                        div()
                            .py_8()
                            .text_color(cx.theme().muted_foreground)
                            .child("暂无脚本执行日志")
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap_1()
                            .children(entries.into_iter().map(|e| {
                                let col = match e.level {
                                    ScriptLogLevel::Error => cx.theme().danger,
                                    ScriptLogLevel::Warning => cx.theme().warning,
                                    ScriptLogLevel::Info => cx.theme().info,
                                    ScriptLogLevel::Debug => cx.theme().muted_foreground,
                                };
                                let time_short = e
                                    .time
                                    .split('T')
                                    .nth(1)
                                    .unwrap_or(&e.time)
                                    .chars()
                                    .take(8)
                                    .collect::<String>();
                                h_flex()
                                    .gap_2()
                                    .items_start()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(time_short),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_semibold()
                                            .text_color(col)
                                            .child(e.level.as_str()),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(cx.theme().primary)
                                            .child(format!("[{}]", e.script_name)),
                                    )
                                    .child(div().flex_1().min_w_0().child(e.message))
                            }))
                            .into_any_element()
                    }),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        m3_text_btn("script-logs-refresh", cx)
                            .icon(IconName::RefreshCw)
                            .label("刷新")
                            .on_click(move |_, _, cx| {
                                let fresh = filter_script_logs(
                                    app_ref.read(cx).scripts.logs(),
                                    sid_ref.as_deref(),
                                );
                                st_ref.update(cx, |s, cx| {
                                    s.entries = fresh;
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        m3_text_danger_btn("script-logs-clear", cx)
                            .label("清空全部日志")
                            .on_click(move |_, _, cx| {
                                app_clr.update(cx, |s, _| s.scripts.clear_logs());
                                st_clr.update(cx, |s, cx| {
                                    s.entries.clear();
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        m3_text_btn("script-logs-close", cx)
                            .label("关闭")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    });
}

// =============================================================================
// 6. Script Engine Settings Dialog
// =============================================================================

struct ScriptSettingsDialogState {
    timeout_input: Entity<InputState>,
    memory_input: Entity<InputState>,
    retention_input: Entity<InputState>,
    stop_on_error: bool,
    auto_update_enabled: bool,
    error: Option<String>,
}

pub fn open_script_settings_dialog(app: Entity<AppState>, window: &mut Window, cx: &mut App) {
    let cur = app.read(cx).scripts.settings().clone();
    let timeout_input =
        cx.new(|cx| InputState::new(window, cx).default_value(cur.timeout_ms.to_string()));
    let memory_input =
        cx.new(|cx| InputState::new(window, cx).default_value(cur.memory_limit_mb.to_string()));
    let retention_input =
        cx.new(|cx| InputState::new(window, cx).default_value(cur.log_retention.to_string()));

    let state = cx.new(|_| ScriptSettingsDialogState {
        timeout_input: timeout_input.clone(),
        memory_input: memory_input.clone(),
        retention_input: retention_input.clone(),
        stop_on_error: cur.stop_on_error,
        auto_update_enabled: cur.auto_update_enabled,
        error: None,
    });

    window.open_dialog(cx, move |dialog, _, cx| {
        let st = state.read(cx);
        let stop_on_error = st.stop_on_error;
        let auto_update = st.auto_update_enabled;
        let err = st.error.clone();

        let st_stop = state.clone();
        let st_auto = state.clone();
        let st_ok = state.clone();
        let app_ok = app.clone();

        dialog
            .title("脚本引擎设置")
            .width(px(480.))
            .child(
                v_flex()
                    .gap_3p5()
                    .py_2()
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .child(div().text_sm().child("单脚本超时上限（ms，100 ~ 120000）"))
                            .child(div().w(rems(7.0)).child(Input::new(&timeout_input).small())),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .child(div().text_sm().child("内存限制（MB，8 ~ 2048）"))
                            .child(div().w(rems(7.0)).child(Input::new(&memory_input).small())),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .child(div().text_sm().child("日志保留条数（100 ~ 10000）"))
                            .child(
                                div()
                                    .w(rems(7.0))
                                    .child(Input::new(&retention_input).small()),
                            ),
                    )
                    .child(hairline(cx))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_sm().child("脚本执行失败时中止后续流水线"))
                            .child(
                                Switch::new("script-set-stop-on-error")
                                    .checked(stop_on_error)
                                    .on_change(move |c, _, cx| {
                                        st_stop.update(cx, |s, cx| {
                                            s.stop_on_error = *c;
                                            cx.notify();
                                        });
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_sm().child("允许远程脚本后台自动检查更新"))
                            .child(
                                Switch::new("script-set-auto-update")
                                    .checked(auto_update)
                                    .on_change(move |c, _, cx| {
                                        st_auto.update(cx, |s, cx| {
                                            s.auto_update_enabled = *c;
                                            cx.notify();
                                        });
                                    }),
                            ),
                    )
                    .when_some(err, |el, msg| {
                        el.child(div().text_xs().text_color(cx.theme().danger).child(msg))
                    }),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        m3_text_btn("script-set-cancel", cx)
                            .label("取消")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("script-set-save")
                            .primary()
                            .px_4()
                            .label("保存设置")
                            .on_click(move |_, window, cx| {
                                let s = st_ok.read(cx);
                                let timeout: u64 =
                                    match s.timeout_input.read(cx).value().trim().parse() {
                                        Ok(v) if (100..=120_000).contains(&v) => v,
                                        _ => {
                                            st_ok.update(cx, |st, cx| {
                                                st.error = Some(
                                                    "超时上限需为 100 ~ 120000 ms".to_string(),
                                                );
                                                cx.notify();
                                            });
                                            return;
                                        }
                                    };
                                let mem: usize =
                                    match s.memory_input.read(cx).value().trim().parse() {
                                        Ok(v) if (8..=2048).contains(&v) => v,
                                        _ => {
                                            st_ok.update(cx, |st, cx| {
                                                st.error =
                                                    Some("内存限制需为 8 ~ 2048 MB".to_string());
                                                cx.notify();
                                            });
                                            return;
                                        }
                                    };
                                let ret: usize =
                                    match s.retention_input.read(cx).value().trim().parse() {
                                        Ok(v) if (100..=10_000).contains(&v) => v,
                                        _ => {
                                            st_ok.update(cx, |st, cx| {
                                                st.error = Some(
                                                    "日志保留条数需为 100 ~ 10000".to_string(),
                                                );
                                                cx.notify();
                                            });
                                            return;
                                        }
                                    };
                                let next = ScriptSettings {
                                    timeout_ms: timeout,
                                    memory_limit_mb: mem,
                                    log_retention: ret,
                                    stop_on_error: s.stop_on_error,
                                    auto_update_enabled: s.auto_update_enabled,
                                };
                                if let Err(e) =
                                    app_ok.update(cx, |a, cx| a.update_script_settings(next, cx))
                                {
                                    st_ok.update(cx, |st, cx| {
                                        st.error = Some(e);
                                        cx.notify();
                                    });
                                    return;
                                }
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

// =============================================================================
// 7. Script Sandbox Test & Final Config Preview Dialog (5 tabs + Diff viewer)
// =============================================================================

struct ScriptTestDialogState {
    selected_profile_ix: usize,
    active_tab: usize, // 0=差异, 1=执行前, 2=执行后, 3=console, 4=错误与堆栈
    running: bool,
    result: Option<PipelineResult>,
    diff_state: Option<Entity<DiffState>>,
}

/// Opens the Script Test / Final Config Preview dialog.
/// If `single_script` is `Some((id, name, live_code))`, tests that script (including unsaved edits);
/// if `None`, runs the full bound script pipeline for the chosen profile ("预览最终配置").
pub fn open_script_test_dialog(
    app: Entity<AppState>,
    single_script: Option<(String, String, String)>,
    window: &mut Window,
    cx: &mut App,
) {
    let profiles = app.read(cx).profiles.sorted_profiles();
    if profiles.is_empty() {
        app.update(cx, |s, cx| {
            s.emit_notify(
                LogLevel::Warning,
                "请先导入至少一个订阅配置后再测试脚本",
                cx,
            )
        });
        return;
    }

    let state = cx.new(|_| ScriptTestDialogState {
        selected_profile_ix: 0,
        active_tab: 0,
        running: false,
        result: None,
        diff_state: None,
    });

    let title = match &single_script {
        Some((_, name, _)) => format!("测试脚本 · {name}"),
        None => "预览最终生效配置".to_string(),
    };

    let run_test = {
        let app = app.clone();
        let state = state.clone();
        let profiles = profiles.clone();
        let single_script = single_script.clone();
        Rc::new(move |cx: &mut App| {
            let prof_ix = state.read(cx).selected_profile_ix;
            let Some(profile) = profiles.get(prof_ix).cloned() else {
                return;
            };
            let (raw_yaml, settings, steps, script_settings) = {
                let s = app.read(cx);
                let Ok(raw) = s.profiles.read_config_content(&profile.id) else {
                    return;
                };
                let steps = if let Some((sid, sname, code)) = &single_script {
                    let sha = nyanq_core::formatters::sha256_hex(code.as_bytes());
                    vec![ScriptStep {
                        id: sid.clone(),
                        name: sname.clone(),
                        scope: ScriptScope::Global,
                        source: code.clone(),
                        sha256: sha,
                        integrity_error: None,
                    }]
                } else {
                    s.scripts.resolve_steps(&profile.id)
                };
                (raw, s.settings.clone(), steps, s.scripts.settings().clone())
            };

            state.update(cx, |st, cx| {
                st.running = true;
                st.result = None;
                st.diff_state = None;
                cx.notify();
            });

            let state_weak = state.downgrade();
            cx.spawn(async move |cx: &mut AsyncApp| {
                let res = cx
                    .background_spawn(async move {
                        let req = PipelineRequest {
                            raw_yaml,
                            profile_name: profile.name,
                            settings,
                            steps,
                            limits: ScriptExecutionLimits::from(&script_settings),
                            stop_on_error: script_settings.stop_on_error,
                            apply_client_settings: true,
                            compute_diff: true,
                        };
                        ScriptPipeline::run_on_worker_thread(req, None)
                    })
                    .await;

                let _ = state_weak.update(cx, |st, cx| {
                    st.running = false;
                    let patch = similar::TextDiff::from_lines(&res.baseline_yaml, &res.final_yaml)
                        .unified_diff()
                        .header("a/config.yaml", "b/config.yaml")
                        .to_string();
                    let diff_files = DiffFile::parse(&patch).unwrap_or_default();
                    st.diff_state = if diff_files.is_empty() {
                        None
                    } else {
                        Some(cx.new(|cx| DiffState::new(diff_files, cx)))
                    };
                    if !res.ok {
                        st.active_tab = 4;
                    }
                    st.result = Some(res);
                    cx.notify();
                });
            })
            .detach();
        })
    };

    // Kick off an initial sandbox test run immediately upon opening
    run_test(cx);

    window.open_dialog(cx, move |dialog, _, cx| {
        let st = state.read(cx);
        let prof_ix = st.selected_profile_ix;
        let active_tab = st.active_tab;
        let running = st.running;
        let result = st.result.clone();
        let diff_state = st.diff_state.clone();

        let st_tab = state.clone();
        let run_c = run_test.clone();

        let profile_chips = h_flex().items_center().gap_1p5().flex_wrap().children(
            profiles.iter().enumerate().map(|(i, pr)| {
                let is_sel = i == prof_ix;
                let st_p = state.clone();
                let run_p = run_test.clone();
                m3_filter_chip(
                    SharedString::from(format!("script-test-prof-{}", pr.id)),
                    pr.name.clone(),
                    is_sel,
                    move |_, cx| {
                        st_p.update(cx, |s, cx| {
                            s.selected_profile_ix = i;
                            cx.notify();
                        });
                        run_p(cx);
                    },
                    cx,
                )
            }),
        );

        let status_line = match (&result, running) {
            (_, true) => m3_pill("正在沙盒中运行…", PillTone::Info, true, cx).into_any_element(),
            (Some(r), false) if r.ok => m3_pill(
                format!("执行成功 · {} 处差异 · {} ms", r.diff.total, r.elapsed_ms),
                PillTone::Success,
                true,
                cx,
            )
            .into_any_element(),
            (Some(r), false) => m3_pill(
                format!("执行失败 · {} ms", r.elapsed_ms),
                PillTone::Danger,
                true,
                cx,
            )
            .into_any_element(),
            (None, false) => m3_pill("等待运行", PillTone::Neutral, false, cx).into_any_element(),
        };

        let body = if running {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("正在 QuickJS 沙盒中执行脚本并计算 YAML 差异…")
                .into_any_element()
        } else if let Some(res) = result {
            match active_tab {
                0 => {
                    if let Some(ds) = diff_state {
                        div()
                            .w_full()
                            .h_full()
                            .rounded(cx.theme().radius)
                            .border_1()
                            .border_color(cx.theme().border)
                            .overflow_hidden()
                            .child(Diff::new(&ds).h_full().header_visible(false))
                            .into_any_element()
                    } else if res.diff.entries.is_empty() {
                        div()
                            .p_6()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("脚本未对配置产生结构性变化")
                            .into_any_element()
                    } else {
                        v_flex()
                            .id("script-test-diffs")
                            .size_full()
                            .overflow_y_scrollbar()
                            .gap_1p5()
                            .children(res.diff.entries.iter().map(|d| {
                                let kind_tag = match d.kind {
                                    DiffKind::Added => {
                                        m3_pill("新增", PillTone::Success, false, cx)
                                    }
                                    DiffKind::Removed => {
                                        m3_pill("删除", PillTone::Danger, false, cx)
                                    }
                                    DiffKind::Changed => {
                                        m3_pill("修改", PillTone::Warning, false, cx)
                                    }
                                };
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .p_2()
                                    .rounded(cx.theme().radius)
                                    .bg(cx.theme().muted.opacity(0.4))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_xs()
                                    .child(kind_tag)
                                    .child(div().font_semibold().child(d.path.clone()))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_color(cx.theme().muted_foreground)
                                            .truncate()
                                            .child(format!("{} → {}", d.before, d.after)),
                                    )
                            }))
                            .into_any_element()
                    }
                }
                1 => code_preview_box("script-test-before", res.baseline_yaml, cx),
                2 => code_preview_box("script-test-after", res.final_yaml, cx),
                3 => {
                    let logs: Vec<String> = res
                        .steps
                        .iter()
                        .flat_map(|st| {
                            st.logs.iter().map(|line| {
                                format!(
                                    "[{}] {}: {}",
                                    st.script_name,
                                    line.level.as_str(),
                                    line.message
                                )
                            })
                        })
                        .collect();
                    code_preview_box(
                        "script-test-console",
                        if logs.is_empty() {
                            "（无 console 输出）".to_string()
                        } else {
                            logs.join("\n")
                        },
                        cx,
                    )
                }
                _ => {
                    let mut lines = Vec::new();
                    if !res.error.is_empty() {
                        lines.push(format!("错误：{}", res.error));
                    }
                    for step in &res.steps {
                        if !step.error.is_empty() {
                            lines.push(format!("\n脚本 [{}]：{}", step.script_name, step.error));
                        }
                        if !step.stack.is_empty() {
                            lines.push(step.stack.clone());
                        }
                    }
                    for w in &res.warnings {
                        lines.push(format!("警告：{w}"));
                    }
                    code_preview_box(
                        "script-test-errors",
                        if lines.is_empty() {
                            "没有错误或警告".to_string()
                        } else {
                            lines.join("\n")
                        },
                        cx,
                    )
                }
            }
        } else {
            div().into_any_element()
        };

        dialog
            .title(title.clone())
            .width(px(860.))
            .child(
                v_flex()
                    .gap_3()
                    .py_2()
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
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("目标订阅："),
                                    )
                                    .child(profile_chips),
                            )
                            .child(status_line),
                    )
                    .child(m3_segmented(
                        "script-test-tabs",
                        &["修改差异", "执行前", "执行后", "console 日志", "错误与堆栈"],
                        active_tab,
                        true,
                        move |ix, _, cx| {
                            st_tab.update(cx, |s, cx| {
                                s.active_tab = ix;
                                cx.notify();
                            });
                        },
                        cx,
                    ))
                    .child(div().w_full().h(rems(24.0)).flex().child(body)),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("script-test-rerun")
                            .secondary()
                            .px_3p5()
                            .icon(IconName::Play)
                            .label("重新测试")
                            .loading(running)
                            .on_click(move |_, _, cx| run_c(cx)),
                    )
                    .child(
                        Button::new("script-test-close")
                            .primary()
                            .px_4()
                            .label("关闭")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    });
}

fn filter_script_logs(all: &[ScriptLogEntry], script_id: Option<&str>) -> Vec<ScriptLogEntry> {
    let mut out: Vec<ScriptLogEntry> = all
        .iter()
        .filter(|e| script_id.is_none_or(|id| e.script_id == id))
        .cloned()
        .collect();
    if out.len() > 500 {
        out.drain(..out.len() - 500);
    }
    out
}

fn code_preview_box(id: &'static str, text: String, cx: &App) -> gpui_kit::AnyElement {
    v_flex()
        .id(id)
        .size_full()
        .overflow_scrollbar()
        .p_3()
        .rounded(cx.theme().radius)
        .bg(cx.theme().background)
        .border_1()
        .border_color(cx.theme().border)
        .font_family(cx.theme().mono_font_family.clone())
        .text_xs()
        .text_color(cx.theme().foreground)
        .child(text)
        .into_any_element()
}

// =============================================================================
// 8. Remote Script Update Diff Dialog
// =============================================================================

pub fn open_script_update_diff_dialog(
    script_name: String,
    before_sha: String,
    after_sha: String,
    before_code: String,
    after_code: String,
    window: &mut Window,
    cx: &mut App,
) {
    let patch = similar::TextDiff::from_lines(&before_code, &after_code)
        .unified_diff()
        .header("a/script.js", "b/script.js")
        .to_string();
    let files = DiffFile::parse(&patch).unwrap_or_default();
    let diff_state = cx.new(|cx| DiffState::new(files, cx));
    let before_short: String = before_sha.chars().take(12).collect();
    let after_short: String = after_sha.chars().take(12).collect();

    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .title(format!("远程脚本已更新 · {script_name}"))
            .width(px(820.))
            .child(
                v_flex()
                    .gap_3()
                    .py_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("SHA-256 变更：")
                            .child(m3_pill(before_short.clone(), PillTone::Neutral, false, cx))
                            .child("→")
                            .child(m3_pill(after_short.clone(), PillTone::Success, false, cx)),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(rems(24.0))
                            .rounded(cx.theme().radius)
                            .border_1()
                            .border_color(cx.theme().border)
                            .overflow_hidden()
                            .child(Diff::new(&diff_state).h_full().header_visible(false)),
                    ),
            )
            .footer(
                DialogFooter::new().child(
                    Button::new("script-diff-close")
                        .primary()
                        .px_4()
                        .label("知道了")
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
            )
    });
}
