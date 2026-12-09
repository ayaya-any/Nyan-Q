use crate::state::AppState;
use crate::theme::nyan_palette;
use crate::ui::{PillTone, m3_pill, m3_progress_bar, m3_text_btn};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::{
    App, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, Window,
    div, prelude::FluentBuilder as _, px, rems,
};
use nyanq_core::formatters::format_bytes;
use nyanq_core::types::{LogLevel, UpdateDownloadState, UpdateInfo};
use nyanq_core::update_checker::{UpdateChecker, format_release_notes_markdown};
use std::path::Path;

pub fn open_update_dialog(
    app: Entity<AppState>,
    info: UpdateInfo,
    window: &mut Window,
    cx: &mut App,
) {
    let notes_md = format_release_notes_markdown(&info.notes_markdown);
    let version = info.version.clone();
    let release_url = info.release_url.clone();
    let published = info.published_at.clone();
    let asset_desc = info
        .asset
        .as_ref()
        .map(|a| {
            format!(
                "{} · {}",
                if a.is_installer {
                    "安装程序"
                } else {
                    "便携压缩包"
                },
                format_bytes(a.size)
            )
        })
        .unwrap_or_else(|| "仅发布页手动下载".to_string());

    window.open_dialog(cx, move |dialog, _, cx| {
        let p = nyan_palette(cx);
        let dl_state = app.read(cx).update_download_state.clone();
        let is_busy_or_ready = matches!(
            dl_state,
            UpdateDownloadState::FetchingChecksums
                | UpdateDownloadState::Downloading { .. }
                | UpdateDownloadState::Verifying
                | UpdateDownloadState::Ready { .. }
        );
        let app_skip = app.clone();
        let app_dl = app.clone();
        let ver_skip = version.clone();
        let notes = notes_md.clone();
        let rel_url = release_url.clone();

        let primary_btn = match &dl_state {
            UpdateDownloadState::Idle | UpdateDownloadState::Failed { .. } => {
                Button::new("update-start-download")
                    .primary()
                    .px_4()
                    .icon(IconName::Download)
                    .label("下载并校验更新")
                    .disabled(info.asset.is_none())
                    .on_click(move |_, _, cx| {
                        app_dl.update(cx, |s, cx| s.start_update_download(cx));
                    })
                    .into_any_element()
            }
            UpdateDownloadState::FetchingChecksums
            | UpdateDownloadState::Downloading { .. }
            | UpdateDownloadState::Verifying => Button::new("update-downloading")
                .primary()
                .px_4()
                .loading(true)
                .disabled(true)
                .label("正在下载…")
                .into_any_element(),
            UpdateDownloadState::Ready {
                file_path,
                is_installer,
                ..
            } => {
                let fp = file_path.clone();
                let inst = *is_installer;
                let app_launch = app.clone();
                Button::new("update-launch-ready")
                    .primary()
                    .px_4()
                    .icon(if inst {
                        IconName::Download
                    } else {
                        IconName::FolderOpen
                    })
                    .label(if inst {
                        "立即安装并退出"
                    } else {
                        "打开所在文件夹"
                    })
                    .on_click(move |_, _, cx| {
                        let path = Path::new(&fp);
                        let res = if inst {
                            UpdateChecker::launch_installer(path)
                        } else {
                            UpdateChecker::reveal_in_explorer(path)
                        };
                        match res {
                            Ok(()) => {
                                if inst {
                                    app_launch.update(cx, |s, _| s.shutdown());
                                    cx.quit();
                                }
                            }
                            Err(e) => {
                                app_launch.update(cx, |s, cx| {
                                    s.emit_notify(LogLevel::Error, e, cx)
                                });
                            }
                        }
                    })
                    .into_any_element()
            }
        };

        let progress_block = match &dl_state {
            UpdateDownloadState::Idle => None,
            UpdateDownloadState::FetchingChecksums => Some(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.on_surface_variant)
                            .child("正在获取 SHA256SUMS.txt 校验清单…"),
                    )
                    .child(Progress::new("update-dl-prog").loading(true).small())
                    .into_any_element(),
            ),
            UpdateDownloadState::Downloading { received, total } => {
                let pct = if *total > 0 {
                    ((*received as f64 / *total as f64) * 100.0).clamp(0.0, 100.0) as f32
                } else {
                    0.0
                };
                Some(
                    v_flex()
                        .gap_1p5()
                        .child(
                            h_flex()
                                .w_full()
                                .justify_between()
                                .text_xs()
                                .child(
                                    div().text_color(p.on_surface_variant).child(format!(
                                        "正在下载更新：{} / {}",
                                        format_bytes(*received),
                                        format_bytes(*total)
                                    )),
                                )
                                .child(
                                    div()
                                        .font_semibold()
                                        .text_color(p.primary)
                                        .child(format!("{pct:.0}%")),
                                ),
                        )
                        .child(m3_progress_bar(pct, 6.0, cx))
                        .into_any_element(),
                )
            }
            UpdateDownloadState::Verifying => Some(
                div()
                    .text_xs()
                    .text_color(p.primary)
                    .child("正在验证 SHA-256 完整性…")
                    .into_any_element(),
            ),
            UpdateDownloadState::Ready { sha256, .. } => Some(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(m3_pill("SHA-256 校验通过", PillTone::Success, true, cx))
                    .child(
                        div()
                            .text_xs()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_color(p.success)
                            .child(sha256.chars().take(16).collect::<String>()),
                    )
                    .into_any_element(),
            ),
            UpdateDownloadState::Failed { message } => Some(
                div()
                    .text_xs()
                    .text_color(p.error)
                    .child(format!("下载或校验失败：{message}"))
                    .into_any_element(),
            ),
        };

        dialog
            .title("发现新版本")
            .width(px(620.))
            .child(
                v_flex()
                    .gap_3()
                    .py_2()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(m3_pill(
                                        format!("当前 v{}", nyanq_core::VERSION),
                                        PillTone::Neutral,
                                        false,
                                        cx,
                                    ))
                                    .child(
                                        Icon::new(IconName::ArrowRight)
                                            .small()
                                            .text_color(p.on_surface_variant),
                                    )
                                    .child(m3_pill(
                                        format!("新版本 v{version}"),
                                        PillTone::Primary,
                                        true,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.on_surface_variant)
                                    .child(format!(
                                        "{asset_desc}{}",
                                        if published.is_empty() {
                                            String::new()
                                        } else {
                                            format!(" · {}", &published[..published.len().min(10)])
                                        }
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_size(rems(0.8125))
                            .font_semibold()
                            .text_color(p.on_surface)
                            .child("更新说明"),
                    )
                    .child(
                        v_flex()
                            .id("update-notes-scroll")
                            .h(rems(16.0))
                            .overflow_y_scrollbar()
                            .p_3p5()
                            .rounded(px(14.))
                            .bg(p.surface_container)
                            .border_1()
                            .border_color(p.outline_variant)
                            .child(TextView::markdown("update-release-notes", notes)),
                    )
                    .when_some(progress_block, |el, pb| el.child(pb)),
            )
            .footer(
                DialogFooter::new().justify_between().child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div().when(!rel_url.is_empty(), |el| {
                                let url_c = rel_url.clone();
                                el.child(
                                    m3_text_btn("update-release-link", cx)
                                        .icon(IconName::ExternalLink)
                                        .label("GitHub 发布页")
                                        .on_click(move |_, _, cx| cx.open_url(&url_c)),
                                )
                            }),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .when(!is_busy_or_ready, |el| {
                                    el.child(
                                        m3_text_btn("update-skip-ver", cx)
                                            .label("跳过此版本")
                                            .on_click(move |_, window, cx| {
                                                app_skip.update(cx, |s, cx| {
                                                    s.skip_update_version(ver_skip.clone(), cx)
                                                });
                                                window.close_dialog(cx);
                                            }),
                                    )
                                })
                                .child(
                                    m3_text_btn("update-later", cx)
                                        .label("稍后再说")
                                        .on_click(|_, window, cx| window.close_dialog(cx)),
                                )
                                .child(primary_btn),
                        ),
                ),
            )
    });
}
