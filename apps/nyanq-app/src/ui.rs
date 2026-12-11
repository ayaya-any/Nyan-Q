use crate::theme::{delay_semantic_color, nyan_palette};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Div, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, Size, StatefulInteractiveElement as _, Styled as _,
    Window, div, linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px, relative,
    rems,
};
use nyanq_core::formatters::{DelayTier, delay_text, delay_tier};
use std::rc::Rc;

/// Semantic tone palette for Material 3 pills (`M3Pill`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillTone {
    Primary,
    Info,
    Success,
    Warning,
    Danger,
    Neutral,
    SecondaryTint,
}

/// Standard workspace page insets and the gap between its header and content.
pub(crate) fn workspace_page() -> Div {
    v_flex()
        .size_full()
        .px_8()
        .pt(px(18.))
        .pb(px(22.))
        .gap_3p5()
}

/// Standard top header for every workspace page, matching Qt `PageHeader`:
/// 26px Bold title, optional 14px subtitle (hidden when empty), right-aligned action row.
pub fn page_header(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    actions: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> Div {
    let p = nyan_palette(cx);
    let subtitle_str: SharedString = subtitle.into();
    let has_sub = !subtitle_str.trim().is_empty();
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
                    div()
                        .text_size(rems(1.625))
                        .line_height(relative(1.22))
                        .font_bold()
                        .text_color(p.on_surface)
                        .child(title.into()),
                )
                .when(has_sub, |el| {
                    el.child(
                        div()
                            .text_sm()
                            .line_height(px(16.))
                            .text_color(p.on_surface_variant)
                            .child(subtitle_str),
                    )
                }),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .children(actions),
        )
}

/// Elevated Material 3 surface card (`M3Card`, 20px radius, `surfaceContainer` bg, 1px outlineVariant).
pub fn card(cx: &App) -> Div {
    let p = nyan_palette(cx);
    v_flex()
        .bg(p.surface_container)
        .border_1()
        .border_color(p.outline_variant)
        .rounded(cx.theme().radius_lg)
        .px_5()
        .py_4()
        .gap_3()
        .min_w_0()
}

/// Full-height card holding a fixed toolbar above a scrolling list.
pub(crate) fn workspace_list_card(cx: &App) -> Div {
    card(cx)
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(17.))
        .pt(px(13.))
        .pb(px(11.))
        .gap_2p5()
}

/// Filtered indices and fixed row sizes shared across redraws of a virtual list.
pub(crate) struct FilteredRows {
    row_size: Size<Pixels>,
    revision: Option<u64>,
    query: String,
    indices: Vec<usize>,
    sizes: Rc<Vec<Size<Pixels>>>,
}

impl FilteredRows {
    pub(crate) fn new(row_height: Pixels) -> Self {
        Self {
            row_size: Size::new(px(0.), row_height),
            revision: None,
            query: String::new(),
            indices: Vec::new(),
            sizes: Rc::default(),
        }
    }

    pub(crate) fn update<T>(
        &mut self,
        rows: &[T],
        revision: u64,
        query: &str,
        mut matches: impl FnMut(&T) -> bool,
    ) {
        if self.revision == Some(revision) && self.query == query {
            return;
        }

        self.revision = Some(revision);
        self.query.clear();
        self.query.push_str(query);
        self.indices.clear();
        let count = if query.is_empty() {
            rows.len()
        } else {
            self.indices.extend(
                rows.iter()
                    .enumerate()
                    .filter_map(|(index, row)| matches(row).then_some(index)),
            );
            self.indices.len()
        };
        if self.sizes.len() != count {
            self.sizes = Rc::new(vec![self.row_size; count]);
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.sizes.len()
    }

    pub(crate) fn index(&self, visible_index: usize) -> usize {
        if self.query.is_empty() {
            visible_index
        } else {
            self.indices[visible_index]
        }
    }

    pub(crate) fn sizes(&self) -> Rc<Vec<Size<Pixels>>> {
        self.sizes.clone()
    }
}

/// Compact Material 3 card used by dense dashboard tiles.
pub fn card_compact(cx: &App) -> Div {
    let p = nyan_palette(cx);
    v_flex()
        .bg(p.surface_container)
        .border_1()
        .border_color(p.outline_variant)
        .rounded(cx.theme().radius_lg)
        .px_4()
        .py_3()
        .gap_2()
        .min_w_0()
}

/// Brand-tinted rounded square icon badge matching Qt `M3IconLabel::setBadge(true)`.
pub fn m3_icon_badge(icon: IconName, box_rem: f32, icon_rem: f32, radius_px: f32, cx: &App) -> Div {
    let p = nyan_palette(cx);
    div()
        .w(rems(box_rem))
        .h(rems(box_rem))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius_px))
        .bg(p.primary.opacity(0.11))
        .text_color(p.primary)
        .child(Icon::new(icon).size(rems(icon_rem)).text_color(p.primary))
}

/// Compact card title row with optional right-aligned extra element.
pub fn card_header(title: impl Into<SharedString>, extra: Option<AnyElement>, cx: &App) -> Div {
    let p = nyan_palette(cx);
    let mut row = h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_size(rems(0.9375))
                .font_semibold()
                .text_color(p.on_surface)
                .child(title.into()),
        );
    if let Some(el) = extra {
        row = row.child(el);
    }
    row
}

/// Card title row with a leading 24x24 brand icon badge matching Qt Dashboard cards.
pub fn card_header_icon(
    icon: IconName,
    title: impl Into<SharedString>,
    extra: Option<AnyElement>,
    cx: &App,
) -> Div {
    let p = nyan_palette(cx);
    let mut row = h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(m3_icon_badge(icon, 1.5, 0.9, 8.0, cx))
                .child(
                    div()
                        .text_size(rems(0.9375))
                        .font_semibold()
                        .text_color(p.on_surface)
                        .truncate()
                        .child(title.into()),
                ),
        );
    if let Some(el) = extra {
        row = row.child(el);
    }
    row
}

/// Subtle horizontal hairline divider inside a card or section (`1px outlineVariant`).
pub fn hairline(cx: &App) -> Div {
    div()
        .w_full()
        .h_px()
        .flex_shrink_0()
        .bg(nyan_palette(cx).outline_variant)
}

/// Small circular semantic status indicator dot.
pub fn status_dot(color: Hsla) -> Div {
    div().size_2().flex_shrink_0().rounded_full().bg(color)
}

/// Low-saturation Material 3 pill matching Qt `M3Pill`:
/// 24px height, full-pill corners, borderless, 11px DemiBold, optional 6px status dot.
pub fn m3_pill(label: impl Into<SharedString>, tone: PillTone, with_dot: bool, cx: &App) -> Div {
    let p = nyan_palette(cx);
    let (bg, fg, dot) = match tone {
        PillTone::Primary | PillTone::Info => {
            (p.primary_container, p.on_primary_container, p.primary)
        }
        PillTone::Success => (p.success.opacity(0.13), p.success, p.success),
        PillTone::Warning => (p.warning.opacity(0.15), p.warning, p.warning),
        PillTone::Danger => (p.error.opacity(0.13), p.error, p.error),
        PillTone::Neutral => (
            p.surface_container_high,
            p.on_surface_variant,
            p.on_surface_variant,
        ),
        PillTone::SecondaryTint => (p.secondary.opacity(0.13), p.secondary, p.secondary),
    };
    h_flex()
        .h_6()
        .flex_shrink_0()
        .items_center()
        .gap_1p5()
        .px_2p5()
        .rounded_full()
        .bg(bg)
        .text_size(rems(0.6875))
        .font_semibold()
        .text_color(fg)
        .when(with_dot, |el| {
            el.child(
                div()
                    .w(px(6.))
                    .h(px(6.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(dot),
            )
        })
        .child(label.into())
}

/// Compact neutral pill with semantic latency dot matching Qt `ProxyNodeCard`'s delay badge.
pub fn m3_node_delay_pill(
    node_name: &str,
    node_type: &str,
    delay_ms: i32,
    selected: bool,
    cx: &App,
) -> Div {
    let p = nyan_palette(cx);
    let is_direct =
        node_name.eq_ignore_ascii_case("DIRECT") || node_type.eq_ignore_ascii_case("Direct");
    let is_reject = node_name.eq_ignore_ascii_case("REJECT")
        || node_name.eq_ignore_ascii_case("REJECT-DROP")
        || node_type.eq_ignore_ascii_case("Reject")
        || node_type.eq_ignore_ascii_case("RejectDrop")
        || node_type.eq_ignore_ascii_case("Pass");

    let (text, dot_color, text_color) = if is_direct {
        (
            "直连".to_string(),
            p.delay_fast,
            if selected {
                p.on_secondary_container
            } else {
                p.on_surface_variant
            },
        )
    } else if is_reject {
        (
            "拒绝".to_string(),
            p.error,
            if selected {
                p.on_secondary_container
            } else {
                p.on_surface_variant
            },
        )
    } else {
        let tier = delay_tier(delay_ms);
        let semantic = delay_semantic_color(tier, cx.theme());
        let txt_col = match tier {
            DelayTier::Timeout => p.error,
            _ if selected => p.on_secondary_container,
            _ => p.on_surface_variant,
        };
        (delay_text(node_name, delay_ms), semantic, txt_col)
    };

    let bg = if selected {
        p.on_secondary_container.opacity(0.09)
    } else {
        p.on_surface.opacity(0.065)
    };

    h_flex()
        .h_5()
        .flex_shrink_0()
        .items_center()
        .gap_1p5()
        .px_2()
        .rounded_full()
        .bg(bg)
        .text_size(rems(0.6875))
        .font_semibold()
        .text_color(text_color)
        .child(
            div()
                .w(px(6.))
                .h(px(6.))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot_color),
        )
        .child(text)
}

/// Qt-style `M3SegmentedControl`: `surfaceContainerHigh` track + `1px outlineVariant` border
/// + `primaryContainer` active capsule without drop shadow.
pub fn m3_segmented(
    id: impl Into<SharedString>,
    items: &[&str],
    selected_ix: usize,
    compact: bool,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let p = nyan_palette(cx);
    let base_id: SharedString = id.into();
    let cb = Rc::new(on_select);
    let height = if compact { rems(2.0) } else { rems(2.375) };

    h_flex()
        .h(height)
        .p(px(3.))
        .gap(px(2.))
        .rounded(cx.theme().radius)
        .bg(p.surface_container_high)
        .border_1()
        .border_color(p.outline_variant)
        .items_center()
        .children(items.iter().enumerate().map(|(ix, label)| {
            let active = ix == selected_ix;
            let cb_c = cb.clone();
            let seg_id = SharedString::from(format!("{base_id}-{ix}"));
            let label_owned = (*label).to_string();
            div()
                .id(seg_id)
                .test_support()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .px_2p5()
                .rounded(px(9.))
                .cursor_pointer()
                .whitespace_nowrap()
                .text_xs()
                .when(active, |el| {
                    el.bg(p.primary_container)
                        .text_color(p.on_primary_container)
                        .font_semibold()
                })
                .when(!active, |el| {
                    el.text_color(p.on_surface_variant)
                        .hover(|s| s.text_color(p.on_surface))
                })
                .on_click(move |_, window, cx| cb_c(ix, window, cx))
                .child(label_owned)
        }))
}

/// Qt-style `M3FilterChip`: 32px full-capsule pill, outline when unselected,
/// `secondaryContainer` fill when selected.
pub fn m3_filter_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let p = nyan_palette(cx);
    div()
        .id(id)
        .test_support()
        .h_8()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .px_3p5()
        .rounded_full()
        .cursor_pointer()
        .whitespace_nowrap()
        .text_xs()
        .when(selected, |el| {
            el.bg(p.secondary_container)
                .text_color(p.on_secondary_container)
                .font_semibold()
        })
        .when(!selected, |el| {
            el.border_1()
                .border_color(p.outline_variant)
                .text_color(p.on_surface_variant)
                .hover(|s| s.bg(p.on_surface.opacity(0.06)).text_color(p.on_surface))
        })
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(label.into())
}

/// Horizontal `primary -> secondary` gradient progress bar over a `surfaceContainerHighest` track,
/// matching Qt `M3ProgressBar`.
pub fn m3_progress_bar(value_pct: f32, height_px: f32, cx: &App) -> Div {
    let p = nyan_palette(cx);
    let pct = value_pct.clamp(0.0, 100.0) / 100.0;
    div()
        .w_full()
        .h(px(height_px))
        .rounded_full()
        .bg(p.surface_container_highest)
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(pct))
                .rounded_full()
                .bg(linear_gradient(
                    90.,
                    linear_color_stop(p.primary, 0.),
                    linear_color_stop(p.secondary, 1.),
                )),
        )
}

/// Qt-style circular standard icon button (`M3IconButton::Standard`).
pub fn m3_icon_btn(id: impl Into<ElementId>, icon: IconName, tooltip: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .rounded(px(9999.))
        .icon(icon)
        .tooltip(tooltip)
}

/// Qt-style circular tonal icon button (`M3IconButton::Tonal`).
pub fn m3_tonal_icon_btn(
    id: impl Into<ElementId>,
    icon: IconName,
    tooltip: &'static str,
) -> Button {
    Button::new(id)
        .secondary()
        .rounded(px(9999.))
        .icon(icon)
        .tooltip(tooltip)
}

/// Qt-style circular icon button with soft red danger hover (`M3IconButton::setDangerOnHover(true)`).
pub fn m3_danger_icon_btn(
    id: impl Into<ElementId>,
    icon: IconName,
    tooltip: &'static str,
    cx: &App,
) -> Button {
    let p = nyan_palette(cx);
    let variant = ButtonCustomVariant::new(cx)
        .color(cx.theme().transparent)
        .foreground(p.on_surface_variant)
        .hover(p.error.opacity(0.14))
        .hover_foreground(p.error)
        .active(p.error.opacity(0.22));
    Button::new(id)
        .custom(variant)
        .rounded(px(9999.))
        .icon(icon)
        .tooltip(tooltip)
}

/// Qt-style `M3Button::Text` with `primary` ink and gentle hover wash.
pub fn m3_text_btn(id: impl Into<ElementId>, cx: &App) -> Button {
    let p = nyan_palette(cx);
    let variant = ButtonCustomVariant::new(cx)
        .color(cx.theme().transparent)
        .foreground(p.primary)
        .hover(p.primary.opacity(0.10))
        .hover_foreground(p.primary)
        .active(p.primary.opacity(0.18));
    Button::new(id).custom(variant)
}

/// Qt-style low-emphasis red danger text button (e.g. "全部断开" in Connections header).
pub fn m3_text_danger_btn(id: impl Into<ElementId>, cx: &App) -> Button {
    let p = nyan_palette(cx);
    let variant = ButtonCustomVariant::new(cx)
        .color(cx.theme().transparent)
        .foreground(p.error)
        .hover(p.error.opacity(0.12))
        .hover_foreground(p.error)
        .active(p.error.opacity(0.20));
    Button::new(id).custom(variant)
}

/// Qt-style `M3Button::Outlined`: transparent fill with 1px `outline` border.
pub fn m3_outlined_btn(id: impl Into<ElementId>) -> Button {
    Button::new(id).outline().bg(gpui_kit::transparent_black())
}

/// Qt-style `SearchField`: 38px-class height, 12px radius, leading search icon, cleanable.
pub fn m3_search_input(state: &gpui_kit::Entity<InputState>, cx: &App) -> Input {
    let p = nyan_palette(cx);
    gpui_kit::Styled::h(m3_text_input(state, cx), px(38.))
        .cleanable(true)
        .px_3()
        .text_size(rems(0.8125))
        .prefix(
            Icon::new(IconName::Search)
                .size(px(16.))
                .text_color(p.on_surface),
        )
}

pub(crate) fn m3_text_input(state: &gpui_kit::Entity<InputState>, cx: &App) -> Input {
    let p = nyan_palette(cx);
    // Input::h applies to multiline inputs. Style the single-line frame directly.
    gpui_kit::Styled::h(Input::new(state), px(44.))
        .px_3p5()
        .bg(p.surface_container)
        .border_color(p.outline_variant)
}

/// Centered empty state matching Qt `M3EmptyState`:
/// borderless, 74x74 primary-tinted icon badge, 16px SemiBold title, 14px description.
pub fn empty_state(
    icon: IconName,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    action: Option<AnyElement>,
    cx: &App,
) -> Div {
    let p = nyan_palette(cx);
    let mut box_el = v_flex()
        .w_full()
        .items_center()
        .justify_center()
        .px_6()
        .py_10()
        .gap_2p5()
        .child(m3_icon_badge(icon, 4.625, 2.0, 14.0, cx))
        .child(
            div()
                .text_base()
                .font_semibold()
                .text_color(p.on_surface)
                .child(title.into()),
        )
        .child(
            div()
                .max_w(rems(27.0))
                .text_sm()
                .text_center()
                .text_color(p.on_surface_variant)
                .child(description.into()),
        );
    if let Some(el) = action {
        box_el = box_el.child(div().pt_2().child(el));
    }
    box_el
}

/// Two-column labeled setting row with leading 38x38 brand icon badge (`M3SettingRow`).
pub fn setting_row_with_icon(
    icon: IconName,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let p = nyan_palette(cx);
    let desc: SharedString = description.into();
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap(px(13.))
        .px_1()
        .py(px(9.))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(13.))
                .child(m3_icon_badge(icon, 2.375, 1.25, 10.0, cx))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .text_size(rems(0.8125))
                                .line_height(px(16.))
                                .font_semibold()
                                .text_color(p.on_surface)
                                .child(title.into()),
                        )
                        .when(!desc.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_xs()
                                    .line_height(px(15.))
                                    .text_color(p.on_surface_variant)
                                    .child(desc),
                            )
                        }),
                ),
        )
        .child(div().flex_shrink_0().child(control))
}

/// Two-column labeled setting row without icon (compact variant).
pub fn setting_row(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let p = nyan_palette(cx);
    let desc: SharedString = description.into();
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_4()
        .py_2()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_size(rems(0.8125))
                        .font_semibold()
                        .text_color(p.on_surface)
                        .child(title.into()),
                )
                .when(!desc.is_empty(), |el| {
                    el.child(div().text_xs().text_color(p.on_surface_variant).child(desc))
                }),
        )
        .child(div().flex_shrink_0().child(control))
}

/// Settings group card with section title, optional subtitle, and hairline-separated rows.
pub fn settings_section(
    title: impl Into<SharedString>,
    subtitle: Option<&str>,
    children: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> Div {
    let p = nyan_palette(cx);
    let mut header = v_flex().gap_1().child(
        div()
            .text_base()
            .line_height(px(19.))
            .font_semibold()
            .text_color(p.on_surface)
            .child(title.into()),
    );
    if let Some(sub) = subtitle {
        header = header.child(
            div()
                .text_xs()
                .line_height(px(15.))
                .text_color(p.on_surface_variant)
                .child(sub.to_string()),
        );
    }

    let mut body_items = Vec::new();
    for (idx, item) in children.into_iter().enumerate() {
        if idx > 0 {
            body_items.push(hairline(cx).into_any_element());
        }
        body_items.push(item);
    }

    card(cx)
        .flex_shrink_0()
        .pb(px(13.))
        .gap_1p5()
        .child(header)
        .child(div().pt_1().child(hairline(cx)))
        .children(body_items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtered_rows_reuse_sizes_and_only_filter_after_changes() {
        let mut filtered = FilteredRows::new(px(52.));
        let rows = ["DIRECT", "REJECT", "PROXY"];
        filtered.update(&rows, 1, "DIRECT", |row| *row == "DIRECT");
        let sizes = filtered.sizes();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered.index(0), 0);

        filtered.update(&rows, 1, "DIRECT", |_| {
            panic!("unchanged query was reapplied")
        });
        assert!(Rc::ptr_eq(&filtered.sizes(), &sizes));

        let changed = ["REJECT", "PROXY", "DIRECT"];
        filtered.update(&changed, 2, "DIRECT", |row| *row == "DIRECT");
        assert_eq!(filtered.index(0), 2);
        assert!(Rc::ptr_eq(&filtered.sizes(), &sizes));

        filtered.update(&changed, 2, "PROXY", |row| *row == "PROXY");
        assert_eq!(filtered.index(0), 1);
        filtered.update(&changed, 2, "", |_| panic!("empty query filtered the rows"));
        assert_eq!(filtered.len(), 3);
        assert_eq!(filtered.index(2), 2);
    }
}
