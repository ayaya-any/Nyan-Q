use crate::scripts::dialogs::open_script_name_dialog;
use crate::state::AppState;
use crate::ui::{card, empty_state, hairline, page_header};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, WindowExt as _,
    h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use nyanq_core::formatters::{
    format_expiry, format_percent, format_quota_bytes, format_relative_time,
    format_update_interval, url_host_display,
};
use nyanq_core::types::{LogLevel, Profile};
use std::cell::Cell;

#[derive(Debug, Clone)]
pub enum ProfilesEvent {
    OpenConfigEditor(String),
    OpenScriptEditor(String),
}

pub struct ProfilesView {
    app: Entity<AppState>,
}

impl EventEmitter<ProfilesEvent> for ProfilesView {}

impl ProfilesView {
    pub fn new(app: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |_, _, cx| cx.notify()).detach();
        Self { app }
    }

    fn trigger_import_file(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择 Clash / Mihomo YAML 配置文件".into()),
        });
        let app = self.app.clone();
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                app.update(cx, |s, cx| s.import_profile_file(path, cx));
            }
        })
        .detach();
    }
}

impl Render for ProfilesView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (busy, profiles, active_name) = {
            let state = self.app.read(cx);
            let busy = state.profile_busy;
            let profiles = state.profiles.sorted_profiles();
            let active_name = state
                .profiles
                .active_profile()
                .map(|p| p.name.clone())
                .unwrap_or_else(|| "未选择".to_string());
            (busy, profiles, active_name)
        };
        let has_profiles = !profiles.is_empty();

        let app_for_import = self.app.clone();
        let mut header_actions = Vec::new();
        if busy {
            header_actions.push(Tag::info().small().child("正在同步订阅…").into_any_element());
        }
        header_actions.push(
            Button::new("profiles-import-file")
                .secondary()
                .small()
                .icon(IconName::Upload)
                .label("导入文件…")
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| this.trigger_import_file(cx)))
                .into_any_element(),
        );
        header_actions.push(
            Button::new("profiles-import-url")
                .primary()
                .small()
                .icon(IconName::Link)
                .label("导入订阅…")
                .disabled(busy)
                .on_click(move |_, window, cx| {
                    open_profile_dialog(app_for_import.clone(), None, window, cx);
                })
                .into_any_element(),
        );

        let summary = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "共 {} 个配置 · 当前激活：{}",
                        profiles.len(),
                        active_name
                    )),
            );

        let content = if profiles.is_empty() {
            let app_empty = self.app.clone();
            card(cx).py_12().child(empty_state(
                IconName::Layers,
                "还没有任何配置",
                "导入远程订阅链接或本地 Clash / Mihomo YAML 文件以开始使用",
                Some(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("profiles-empty-file")
                                .secondary()
                                .small()
                                .icon(IconName::Upload)
                                .label("导入文件…")
                                .on_click(cx.listener(|this, _, _, cx| this.trigger_import_file(cx))),
                        )
                        .child(
                            Button::new("profiles-empty-url")
                                .primary()
                                .small()
                                .icon(IconName::Link)
                                .label("导入订阅…")
                                .on_click(move |_, window, cx| {
                                    open_profile_dialog(app_empty.clone(), None, window, cx);
                                }),
                        )
                        .into_any_element(),
                ),
            ))
        } else {
            let total_profiles = profiles.len();
            let mut cards = Vec::with_capacity(total_profiles);
            for p in profiles {
                cards.push(
                    self.render_profile_card(p, total_profiles, busy, cx)
                        .into_any_element(),
                );
            }
            v_flex().w_full().gap_3().children(cards)
        };

        v_flex()
            .id("profiles-page-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .p_6()
            .gap_4()
            .child(page_header(
                "配置",
                "管理远程订阅与本地 YAML 配置，支持定时更新与在线编辑",
                header_actions,
                cx,
            ))
            .when(has_profiles, |el| el.child(summary))
            .child(content)
    }
}

impl ProfilesView {
    fn render_profile_card(
        &self,
        p: Profile,
        total_profiles: usize,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let pid = p.id.clone();
        let pname = p.name.clone();
        let is_remote = p.is_remote();
        let is_active = p.active;
        let used = p.used_bytes();
        let pct = if p.total > 0 {
            ((used as f64 / p.total as f64) * 100.0).clamp(0.0, 100.0) as f32
        } else {
            0.0
        };

        let meta_parts: Vec<String> = {
            let mut v = Vec::new();
            if is_remote {
                v.push(url_host_display(&p.url));
                v.push(format!(
                    "自动更新：{}",
                    format_update_interval(p.update_interval_hours)
                ));
                if p.expire_at > 0 {
                    v.push(format!("到期：{}", format_expiry(p.expire_at)));
                }
            } else {
                v.push(p.file_name.clone());
            }
            v.push(format!("更新于 {}", format_relative_time(p.updated_at)));
            v
        };

        let app_activate = self.app.clone();
        let app_copy = self.app.clone();
        let app_refresh = self.app.clone();
        let app_edit_sub = self.app.clone();
        let app_script = self.app.clone();
        let app_delete = self.app.clone();

        let p_for_edit = p.clone();
        let pid_act = pid.clone();
        let pid_ref = pid.clone();
        let pid_yaml = pid.clone();
        let pid_script = pid.clone();
        let pid_del = pid.clone();
        let pname_del = pname.clone();
        let url_copy = p.url.clone();
        let view_weak = cx.entity().downgrade();

        let mut actions = h_flex().flex_shrink_0().items_center().gap_1p5();
        if !is_active {
            actions = actions.child(
                Button::new(SharedString::from(format!("profile-activate-{pid}")))
                    .primary()
                    .small()
                    .label("使用")
                    .on_click(move |_, _, cx| {
                        app_activate.update(cx, |s, cx| s.activate_profile(pid_act.clone(), cx));
                    }),
            );
        }
        if is_remote && !url_copy.is_empty() {
            actions = actions
                .child(
                    Button::new(SharedString::from(format!("profile-copy-url-{pid}")))
                        .ghost()
                        .small()
                        .icon(IconName::Copy)
                        .tooltip("复制订阅链接")
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(url_copy.clone()));
                            app_copy.update(cx, |s, cx| {
                                s.emit_notify(LogLevel::Info, "已复制订阅链接", cx)
                            });
                        }),
                )
                .child(
                    Button::new(SharedString::from(format!("profile-refresh-{pid}")))
                        .ghost()
                        .small()
                        .icon(IconName::RefreshCw)
                        .tooltip("立即更新订阅")
                        .disabled(busy)
                        .on_click(move |_, _, cx| {
                            app_refresh.update(cx, |s, cx| s.refresh_profile(pid_ref.clone(), cx));
                        }),
                )
                .child(
                    Button::new(SharedString::from(format!("profile-edit-remote-{pid}")))
                        .ghost()
                        .small()
                        .icon(IconName::SlidersHorizontal)
                        .tooltip("订阅设置…")
                        .on_click(move |_, window, cx| {
                            open_profile_dialog(
                                app_edit_sub.clone(),
                                Some(p_for_edit.clone()),
                                window,
                                cx,
                            );
                        }),
                );
        }

        actions = actions
            .child(
                Button::new(SharedString::from(format!("profile-new-script-{pid}")))
                    .ghost()
                    .small()
                    .icon(IconName::Code)
                    .tooltip("为此配置新建覆写脚本…")
                    .on_click(move |_, window, cx| {
                        let vw = view_weak.clone();
                        open_script_name_dialog(
                            app_script.clone(),
                            Some(pid_script.clone()),
                            move |new_script_id, cx| {
                                let _ = vw.update(cx, |_, cx| {
                                    cx.emit(ProfilesEvent::OpenScriptEditor(new_script_id));
                                });
                            },
                            window,
                            cx,
                        );
                    }),
            )
            .child(
                Button::new(SharedString::from(format!("profile-edit-yaml-{pid}")))
                    .secondary()
                    .small()
                    .icon(IconName::Pencil)
                    .label("编辑")
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ProfilesEvent::OpenConfigEditor(pid_yaml.clone()));
                    })),
            )
            .child(
                Button::new(SharedString::from(format!("profile-delete-{pid}")))
                    .ghost()
                    .small()
                    .icon(IconName::Trash)
                    .tooltip("删除配置…")
                    .on_click(move |_, window, cx| {
                        let app_c = app_delete.clone();
                        let pid_c = pid_del.clone();
                        let name_c = pname_del.clone();
                        let desc = if is_active && total_profiles == 1 {
                            "这是当前唯一的激活配置，删除后 Mihomo 内核将会停止。"
                        } else if is_active {
                            "这是当前正在使用的配置，删除后将自动切换到其他配置并重载内核。"
                        } else {
                            "删除后将永久移除该配置文件，无法恢复。"
                        };
                        window.open_alert_dialog(cx, move |alert, _, _| {
                            let app_ok = app_c.clone();
                            let pid_ok = pid_c.clone();
                            alert
                                .confirm()
                                .title(format!("删除「{name_c}」？"))
                                .description(desc)
                                .ok_text("删除")
                                .ok_variant(ButtonVariant::Danger)
                                .cancel_text("取消")
                                .on_ok(move |_, _, cx| {
                                    app_ok.update(cx, |s, cx| s.delete_profile(pid_ok.clone(), cx));
                                    true
                                })
                        });
                    }),
            );

        card(cx)
            .w_full()
            .when(is_active, |el| el.border_color(theme.primary.opacity(0.65)))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .size_9()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(theme.radius)
                                    .bg(if is_active {
                                        theme.primary.opacity(0.16)
                                    } else {
                                        theme.muted
                                    })
                                    .text_color(if is_active {
                                        theme.primary
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .child(Icon::new(if is_remote {
                                        IconName::Globe
                                    } else {
                                        IconName::FileText
                                    })),
                            )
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
                                                    .child(pname),
                                            )
                                            .child(Tag::secondary().small().child(if is_remote {
                                                "远程订阅"
                                            } else {
                                                "本地文件"
                                            }))
                                            .when(is_active, |el| {
                                                el.child(Tag::success().small().child("使用中"))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .truncate()
                                            .child(meta_parts.join(" · ")),
                                    ),
                            ),
                    )
                    .child(actions),
            )
            .when(p.has_traffic_info(), |el| {
                el.child(hairline(cx)).child(
                    v_flex()
                        .gap_1p5()
                        .child(
                            h_flex()
                                .w_full()
                                .justify_between()
                                .text_xs()
                                .child(
                                    div().text_color(theme.foreground).child(format!(
                                        "已用流量 {} / {}",
                                        format_quota_bytes(used),
                                        format_quota_bytes(p.total)
                                    )),
                                )
                                .child(
                                    div()
                                        .text_color(theme.muted_foreground)
                                        .child(format_percent(used, p.total)),
                                ),
                        )
                        .child(
                            Progress::new(SharedString::from(format!("profile-quota-bar-{pid}")))
                                .value(pct)
                                .xsmall(),
                        ),
                )
            })
    }
}

struct ProfileDialogState {
    name_input: Entity<InputState>,
    url_input: Entity<InputState>,
    custom_hours_input: Entity<InputState>,
    interval_preset_ix: usize, // 0=关闭, 1=6h, 2=12h, 3=24h, 4=自定义
    error: Option<String>,
}

impl ProfileDialogState {
    fn resolved_hours(&self, cx: &App) -> Result<u32, String> {
        match self.interval_preset_ix {
            0 => Ok(0),
            1 => Ok(6),
            2 => Ok(12),
            3 => Ok(24),
            _ => {
                let raw = self.custom_hours_input.read(cx).value().trim().to_string();
                let h: u32 = raw
                    .parse()
                    .map_err(|_| "自定义更新间隔请输入 1 ~ 720 之间的整数小时".to_string())?;
                if !(1..=720).contains(&h) {
                    return Err("自定义更新间隔范围为 1 ~ 720 小时".to_string());
                }
                Ok(h)
            }
        }
    }
}

/// Opens the Import Subscription / Edit Subscription modal dialog.
pub fn open_profile_dialog(
    app: Entity<AppState>,
    editing: Option<Profile>,
    window: &mut Window,
    cx: &mut App,
) {
    let is_edit = editing.is_some();
    let initial_name = editing.as_ref().map(|p| p.name.clone()).unwrap_or_default();
    let initial_url = editing.as_ref().map(|p| p.url.clone()).unwrap_or_default();
    let initial_hours = editing
        .as_ref()
        .map(|p| p.update_interval_hours)
        .unwrap_or(24);
    let (preset_ix, custom_str) = match initial_hours {
        0 => (0, "24".to_string()),
        6 => (1, "6".to_string()),
        12 => (2, "12".to_string()),
        24 => (3, "24".to_string()),
        h => (4, h.to_string()),
    };

    let name_input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("留空将自动从订阅响应头提取")
            .default_value(initial_name)
    });
    let url_input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("https://example.com/subscription")
            .default_value(initial_url)
    });
    let custom_hours_input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("1 - 720")
            .default_value(custom_str)
    });

    let dialog_state = cx.new(|_| ProfileDialogState {
        name_input: name_input.clone(),
        url_input: url_input.clone(),
        custom_hours_input: custom_hours_input.clone(),
        interval_preset_ix: preset_ix,
        error: None,
    });

    let editing_id = editing.map(|p| p.id);
    let initial_focus = Cell::new(true);

    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            if is_edit {
                name_input.focus_handle(cx).focus(window, cx);
            } else {
                url_input.focus_handle(cx).focus(window, cx);
            }
        }
        let st = dialog_state.read(cx);
        let preset_ix = st.interval_preset_ix;
        let error = st.error.clone();

        let ds_tabs = dialog_state.clone();
        let ds_submit = dialog_state.clone();
        let app_submit = app.clone();
        let edit_id_c = editing_id.clone();

        dialog
            .title(if is_edit { "编辑订阅设置" } else { "导入订阅" })
            .width(px(500.))
            .child(
                v_flex()
                    .gap_4()
                    .py_2()
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_sm().font_medium().child("配置名称"))
                            .child(Input::new(&name_input).small()),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_sm().font_medium().child("订阅链接"))
                            .child(Input::new(&url_input).small()),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_sm().font_medium().child("自动更新间隔"))
                            .child(
                                TabBar::new("profile-dialog-interval")
                                    .segmented()
                                    .small()
                                    .selected_index(preset_ix)
                                    .on_click(move |ix, _, cx| {
                                        ds_tabs.update(cx, |s, cx| {
                                            s.interval_preset_ix = *ix;
                                            cx.notify();
                                        });
                                    })
                                    .child(Tab::new().label("关闭"))
                                    .child(Tab::new().label("6 小时"))
                                    .child(Tab::new().label("12 小时"))
                                    .child(Tab::new().label("24 小时"))
                                    .child(Tab::new().label("自定义")),
                            )
                            .when(preset_ix == 4, |el| {
                                el.child(
                                    h_flex()
                                        .items_center()
                                        .gap_2()
                                        .pt_1()
                                        .child(
                                            div()
                                                .w_32()
                                                .child(Input::new(&custom_hours_input).small()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("小时（1 ~ 720）"),
                                        ),
                                )
                            }),
                    )
                    .when_some(error, |el, msg| {
                        el.child(div().text_xs().text_color(cx.theme().danger).child(msg))
                    }),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("profile-dialog-cancel")
                            .secondary()
                            .small()
                            .label("取消")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("profile-dialog-submit")
                            .primary()
                            .small()
                            .label(if is_edit { "保存设置" } else { "导入订阅" })
                            .on_click(move |_, window, cx| {
                                let (name, url, hours_res) = {
                                    let s = ds_submit.read(cx);
                                    (
                                        s.name_input.read(cx).value().trim().to_string(),
                                        s.url_input.read(cx).value().trim().to_string(),
                                        s.resolved_hours(cx),
                                    )
                                };
                                if url.is_empty()
                                    || (!url.starts_with("http://") && !url.starts_with("https://"))
                                {
                                    ds_submit.update(cx, |s, cx| {
                                        s.error = Some("请输入有效的 http:// 或 https:// 订阅链接".to_string());
                                        cx.notify();
                                    });
                                    return;
                                }
                                let hours = match hours_res {
                                    Ok(h) => h,
                                    Err(e) => {
                                        ds_submit.update(cx, |s, cx| {
                                            s.error = Some(e);
                                            cx.notify();
                                        });
                                        return;
                                    }
                                };

                                if let Some(id) = edit_id_c.clone() {
                                    let res = app_submit.update(cx, |s, cx| {
                                        s.update_profile_remote(&id, &name, &url, hours, cx)
                                    });
                                    if let Err(e) = res {
                                        ds_submit.update(cx, |s, cx| {
                                            s.error = Some(e);
                                            cx.notify();
                                        });
                                        return;
                                    }
                                } else {
                                    app_submit.update(cx, |s, cx| {
                                        s.import_profile_url(name, url, hours, cx)
                                    });
                                }
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}
