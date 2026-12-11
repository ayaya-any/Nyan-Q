use crate::scripts::dialogs::open_script_name_dialog;
use crate::state::AppState;
use crate::theme::nyan_palette;
use crate::ui::{
    PillTone, card, empty_state, m3_danger_icon_btn, m3_icon_badge, m3_icon_btn, m3_outlined_btn,
    m3_pill, m3_progress_bar, m3_segmented, m3_text_btn, m3_tonal_icon_btn, page_header,
    workspace_page,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, StyledExt as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px, rems,
};
use nyanq_core::formatters::{
    format_expiry, format_percent, format_quota_bytes, format_relative_time, format_update_interval,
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
        let p = nyan_palette(cx);
        let (busy, profiles) = {
            let state = self.app.read(cx);
            (state.profile_busy, state.profiles.sorted_profiles())
        };
        let remote_count = profiles.iter().filter(|pr| pr.is_remote()).count();

        let app_for_import = self.app.clone();
        let mut header_actions = Vec::new();
        if busy {
            header_actions
                .push(m3_pill("正在更新", PillTone::Warning, true, cx).into_any_element());
        }
        header_actions.push(
            m3_outlined_btn("profiles-import-file")
                .h_10()
                .px_4()
                .icon(IconName::FileUp)
                .label("导入文件")
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| this.trigger_import_file(cx)))
                .into_any_element(),
        );
        header_actions.push(
            Button::new("profiles-import-url")
                .primary()
                .h_10()
                .px_4()
                .icon(IconName::Link)
                .label("导入订阅")
                .disabled(busy)
                .on_click(move |_, window, cx| {
                    open_profile_dialog(app_for_import.clone(), None, window, cx);
                })
                .into_any_element(),
        );

        let summary = h_flex()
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
                        "{} 个配置 · {} 个远程订阅",
                        profiles.len(),
                        remote_count
                    )),
            )
            .child(
                div()
                    .text_size(rems(0.6875))
                    .text_color(p.on_surface_variant)
                    .child("订阅仅保存在本机，不会上传"),
            );

        let content = if profiles.is_empty() {
            let app_empty = self.app.clone();
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(empty_state(
                    IconName::Layers,
                    "还没有任何配置",
                    "导入远程订阅链接或本地 Clash / Mihomo YAML 文件以开始使用",
                    Some(
                        Button::new("profiles-empty-url")
                            .primary()
                            .h_10()
                            .px_5()
                            .icon(IconName::Link)
                            .label("导入订阅")
                            .on_click(move |_, window, cx| {
                                open_profile_dialog(app_empty.clone(), None, window, cx);
                            })
                            .into_any_element(),
                    ),
                    cx,
                ))
                .into_any_element()
        } else {
            let total_profiles = profiles.len();
            let mut cards = Vec::with_capacity(total_profiles);
            for pr in profiles {
                cards.push(
                    self.render_profile_card(pr, total_profiles, busy, cx)
                        .into_any_element(),
                );
            }
            v_flex()
                .id("profiles-list-scroll")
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

        // Sticky header & summary row matching Qt ProfilesPage; only the card list scrolls
        workspace_page()
            .child(page_header("订阅与配置", "", header_actions, cx))
            .child(summary)
            .child(content)
    }
}

impl ProfilesView {
    fn render_profile_card(
        &self,
        pr: Profile,
        total_profiles: usize,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = nyan_palette(cx);
        let pid = pr.id.clone();
        let pname = pr.name.clone();
        let is_remote = pr.is_remote();
        let is_active = pr.active;
        let used = pr.used_bytes();
        let pct = if pr.total > 0 {
            ((used as f64 / pr.total as f64) * 100.0).clamp(0.0, 100.0) as f32
        } else {
            0.0
        };

        let source_line = if is_remote {
            url::Url::parse(&pr.url)
                .ok()
                .and_then(|url| url.host_str().map(|host| format!("订阅 · {host}")))
                .unwrap_or_else(|| "远程订阅".to_string())
        } else {
            format!("本地文件 · {}", pr.file_name)
        };

        let mut meta_parts = vec![format!("更新于 {}", format_relative_time(pr.updated_at))];
        if is_remote {
            meta_parts.push(format!("到期 {}", format_expiry(pr.expire_at)));
            meta_parts.push(if pr.update_interval_hours > 0 {
                format!(
                    "自动更新 · {}",
                    format_update_interval(pr.update_interval_hours)
                )
            } else {
                "自动更新关闭".to_string()
            });
        }

        let app_activate = self.app.clone();
        let app_copy = self.app.clone();
        let app_refresh = self.app.clone();
        let app_edit_sub = self.app.clone();
        let app_script = self.app.clone();
        let app_delete = self.app.clone();

        let p_for_edit = pr.clone();
        let pid_act = pid.clone();
        let pid_ref = pid.clone();
        let pid_yaml = pid.clone();
        let pid_script = pid.clone();
        let pid_del = pid.clone();
        let pname_del = pname.clone();
        let url_copy = pr.url.clone();
        let view_weak = cx.entity().downgrade();

        // Qt ProfileCard: unified 32px circular icon buttons with dangerOnHover delete
        let mut actions = h_flex().flex_shrink_0().items_center().gap(px(5.));
        if !is_active {
            actions = actions.child(
                m3_tonal_icon_btn(
                    SharedString::from(format!("profile-activate-{pid}")),
                    IconName::Check,
                    "切换到此配置",
                )
                .on_click(move |_, _, cx| {
                    app_activate.update(cx, |s, cx| s.activate_profile(pid_act.clone(), cx));
                }),
            );
        }
        if is_remote && !url_copy.is_empty() {
            actions = actions
                .child(
                    m3_icon_btn(
                        SharedString::from(format!("profile-copy-url-{pid}")),
                        IconName::Copy,
                        "复制订阅链接",
                    )
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(url_copy.clone()));
                        app_copy.update(cx, |s, cx| {
                            s.emit_notify(LogLevel::Info, "已复制订阅链接", cx)
                        });
                    }),
                )
                .child(
                    m3_icon_btn(
                        SharedString::from(format!("profile-refresh-{pid}")),
                        IconName::RefreshCw,
                        "立即更新订阅",
                    )
                    .disabled(busy)
                    .on_click(move |_, _, cx| {
                        app_refresh.update(cx, |s, cx| s.refresh_profile(pid_ref.clone(), cx));
                    }),
                )
                .child(
                    m3_icon_btn(
                        SharedString::from(format!("profile-edit-remote-{pid}")),
                        IconName::SlidersHorizontal,
                        "订阅设置",
                    )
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
                m3_tonal_icon_btn(
                    SharedString::from(format!("profile-new-script-{pid}")),
                    IconName::Code,
                    "为此配置新建覆写脚本",
                )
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
                m3_icon_btn(
                    SharedString::from(format!("profile-edit-yaml-{pid}")),
                    IconName::Pencil,
                    "编辑配置文件",
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(ProfilesEvent::OpenConfigEditor(pid_yaml.clone()));
                })),
            )
            .child(
                m3_danger_icon_btn(
                    SharedString::from(format!("profile-delete-{pid}")),
                    IconName::Trash,
                    "删除配置",
                    cx,
                )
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

        // Qt ProfileCard: 3-column layout, 3px left primary accent bar when active,
        // 44x44 top-aligned icon badge, progress bar inside middle column.
        card(cx)
            .relative()
            .w_full()
            .flex_shrink_0()
            .min_h(rems(7.375))
            .pl(px(19.))
            .pr(px(17.))
            .py(px(15.))
            .when(is_active, |el| {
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
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .gap_4()
                            .child(m3_icon_badge(
                                if is_remote {
                                    IconName::CloudDownload
                                } else {
                                    IconName::FileText
                                },
                                2.75,
                                1.35,
                                12.0,
                                cx,
                            ))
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
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(rems(0.9375))
                                                    .font_semibold()
                                                    .text_color(p.on_surface)
                                                    .truncate()
                                                    .child(pname),
                                            )
                                            .child(
                                                m3_pill(
                                                    if is_remote { "订阅" } else { "本地" },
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
                                            .when(is_active, |el| {
                                                el.child(
                                                    m3_pill("使用中", PillTone::Primary, true, cx)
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
                                            .text_xs()
                                            .line_height(px(15.))
                                            .text_color(p.on_surface_variant)
                                            .truncate()
                                            .child(meta_parts.join("　")),
                                    )
                                    .when(pr.has_traffic_info(), |el| {
                                        el.child(
                                            v_flex()
                                                .pt_0p5()
                                                .gap_1()
                                                .child(
                                                    h_flex()
                                                        .w_full()
                                                        .justify_between()
                                                        .text_size(rems(0.6875))
                                                        .line_height(px(13.))
                                                        .child(
                                                            div().text_color(p.on_surface).child(
                                                                format!(
                                                                    "已用 {} / {}",
                                                                    format_quota_bytes(used),
                                                                    format_quota_bytes(pr.total)
                                                                ),
                                                            ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_color(p.on_surface_variant)
                                                                .child(format_percent(
                                                                    used, pr.total,
                                                                )),
                                                        ),
                                                )
                                                .child(m3_progress_bar(pct, 5.0, cx)),
                                        )
                                    }),
                            ),
                    )
                    .child(actions),
            )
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
        let p = nyan_palette(cx);
        let st = dialog_state.read(cx);
        let preset_ix = st.interval_preset_ix;
        let error = st.error.clone();

        let ds_tabs = dialog_state.clone();
        let ds_submit = dialog_state.clone();
        let app_submit = app.clone();
        let edit_id_c = editing_id.clone();

        dialog
            .title(if is_edit {
                "编辑订阅设置"
            } else {
                "导入订阅"
            })
            .width(px(520.))
            .child(
                v_flex()
                    .gap_4()
                    .py_2()
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(rems(0.8125))
                                    .font_semibold()
                                    .child("配置名称"),
                            )
                            .child(Input::new(&name_input).h(rems(2.5))),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(rems(0.8125))
                                    .font_semibold()
                                    .child("订阅链接"),
                            )
                            .child(Input::new(&url_input).h(rems(2.5))),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(rems(0.8125))
                                    .font_semibold()
                                    .child("自动更新间隔"),
                            )
                            .child(m3_segmented(
                                "profile-dialog-interval",
                                &["关闭", "6 小时", "12 小时", "24 小时", "自定义"],
                                preset_ix,
                                true,
                                move |ix, _, cx| {
                                    ds_tabs.update(cx, |s, cx| {
                                        s.interval_preset_ix = ix;
                                        cx.notify();
                                    });
                                },
                                cx,
                            ))
                            .when(preset_ix == 4, |el| {
                                el.child(
                                    h_flex()
                                        .items_center()
                                        .gap_2()
                                        .pt_1()
                                        .child(div().w_32().child(Input::new(&custom_hours_input)))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.on_surface_variant)
                                                .child("小时（1 ~ 720）"),
                                        ),
                                )
                            }),
                    )
                    .when_some(error, |el, msg| {
                        el.child(div().text_xs().text_color(p.error).child(msg))
                    }),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        m3_text_btn("profile-dialog-cancel", cx)
                            .label("取消")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("profile-dialog-submit")
                            .primary()
                            .px_4()
                            .label(if is_edit {
                                "保存设置"
                            } else {
                                "导入订阅"
                            })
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
                                        s.error = Some(
                                            "请输入有效的 http:// 或 https:// 订阅链接".to_string(),
                                        );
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
