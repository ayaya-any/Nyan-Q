use crate::theme::delay_semantic_color;
use gpui_kit::assets::IconName;
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Div, Hsla, IntoElement, ParentElement as _, SharedString, Styled as _, div,
};
use nyanq_core::formatters::{delay_text, delay_tier};

/// Standard top header for every workspace page: title + subtitle on the left,
/// optional action buttons / status badges on the right.
pub fn page_header(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    actions: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> Div {
    let subtitle_str: SharedString = subtitle.into();
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_4()
        .mb_4()
        .child(
            v_flex()
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .text_2xl()
                        .font_semibold()
                        .text_color(cx.theme().foreground)
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .truncate()
                        .child(subtitle_str),
                ),
        )
        .child(h_flex().flex_shrink_0().items_center().gap_2().children(actions))
}

/// Elevated semantic surface card matching Nyan-Q's grouped desktop aesthetic.
pub fn card(cx: &App) -> Div {
    v_flex()
        .bg(cx.theme().group_box)
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius_lg)
        .p_5()
        .gap_3()
        .min_w_0()
}

/// Compact card title row with optional right-aligned extra element.
pub fn card_header(title: impl Into<SharedString>, extra: Option<AnyElement>, cx: &App) -> Div {
    let mut row = h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_base()
                .font_semibold()
                .text_color(cx.theme().foreground)
                .child(title.into()),
        );
    if let Some(el) = extra {
        row = row.child(el);
    }
    row
}

/// Subtle horizontal hairline divider inside a card or section.
pub fn hairline(cx: &App) -> Div {
    div().w_full().h_px().bg(cx.theme().border)
}

/// Small circular semantic status indicator dot.
pub fn status_dot(color: Hsla) -> Div {
    div().size_2().flex_shrink_0().rounded_full().bg(color)
}

/// Latency pill using semantic theme colors for Fast / Medium / Slow / Timeout / Untested.
pub fn delay_pill(node_name: &str, delay_ms: i32, cx: &App) -> Tag {
    let tier = delay_tier(delay_ms);
    let fg = delay_semantic_color(tier, cx.theme());
    let bg = fg.opacity(if cx.theme().is_dark() { 0.16 } else { 0.12 });
    let border = fg.opacity(0.32);
    Tag::custom(bg, fg, border)
        .small()
        .child(delay_text(node_name, delay_ms))
}

/// Shared presentational empty state built on GPUI Kit's `Empty` component.
pub fn empty_state(
    icon: IconName,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    action: Option<AnyElement>,
) -> Empty {
    let mut empty = Empty::new().header(
        EmptyHeader::new()
            .media(
                EmptyMedia::new()
                    .with_variant(EmptyMediaVariant::Icon)
                    .child(Icon::new(icon)),
            )
            .title(EmptyTitle::new().child(title.into()))
            .description(EmptyDescription::new().child(description.into())),
    );
    if let Some(el) = action {
        empty = empty.child(el);
    }
    empty
}

/// Two-column labeled setting row inside a settings card.
pub fn setting_row(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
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
                        .text_sm()
                        .font_medium()
                        .text_color(cx.theme().foreground)
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(desc),
                ),
        )
        .child(div().flex_shrink_0().child(control))
}

/// Settings group card with section title, optional subtitle, and vertical body.
pub fn settings_section(
    title: impl Into<SharedString>,
    subtitle: Option<&str>,
    children: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> Div {
    let mut header = v_flex().gap_0p5().child(
        div()
            .text_base()
            .font_semibold()
            .text_color(cx.theme().foreground)
            .child(title.into()),
    );
    if let Some(sub) = subtitle {
        header = header.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(sub.to_string()),
        );
    }
    card(cx).gap_2().child(header).child(hairline(cx)).children(children)
}
