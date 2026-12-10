//! Shared layout blocks: titled sections, rounded groups of rows, labelled rows.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Width of the label column in a `row`.
pub const LABEL_WIDTH: Pixels = px(112.);

/// A section title, in small capitals.
pub fn section(title: SharedString, cx: &App) -> Div {
    div()
        .px_1()
        .pb_1()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(title.to_uppercase())
}

/// A rounded block of rows, a thin separator between consecutive rows.
pub fn group(rows: impl IntoIterator<Item = AnyElement>, cx: &App) -> Div {
    let theme = cx.theme();
    let mut rows = rows.into_iter().peekable();
    let mut group = v_flex()
        .rounded(theme.radius)
        .bg(theme.group_box)
        .border_1()
        .border_color(theme.border);
    while let Some(row) = rows.next() {
        let last = rows.peek().is_none();
        group = group.child(
            div()
                .when(!last, |d| d.border_b_1().border_color(theme.border))
                .child(row),
        );
    }
    group
}

/// Dialog severity icon: a 40 px rounded tile tinted by `color`.
pub fn alert_icon(icon: IconName, color: Hsla, cx: &App) -> Div {
    div()
        .flex_none()
        .size(px(40.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(cx.theme().radius_lg)
        .bg(color.opacity(0.12))
        .debug_selector(|| "alert-icon".into())
        .child(Icon::new(icon).size_5().text_color(color))
}

/// Label in a fixed column, control on the right, each error stacked under the control.
pub fn row(
    label: SharedString,
    control: impl IntoElement,
    errors: &[SharedString],
    cx: &App,
) -> Div {
    let danger = cx.theme().danger;
    h_flex()
        .items_start()
        .gap_3()
        .px_3()
        .py_2()
        .child(
            div()
                .w(LABEL_WIDTH)
                .flex_none()
                .pt_1()
                .text_sm()
                .child(label),
        )
        .child(v_flex().flex_1().min_w_0().gap_1().child(control).children(
            errors.iter().enumerate().map(|(i, e)| {
                div()
                    .debug_selector(move || format!("row-error-{i}"))
                    .text_xs()
                    .text_color(danger)
                    .child(e.clone())
            }),
        ))
}

/// Label across the row, switch on the right.
pub fn toggle_row(label: impl IntoElement, switch: impl IntoElement) -> Div {
    h_flex()
        .gap_3()
        .px_3()
        .py_2()
        .child(div().flex_1().min_w_0().text_sm().child(label))
        .child(switch)
}

#[cfg(test)]
mod tests {
    use gpui_kit::InteractiveElement;
    use gpui_kit::{Context, IntoElement, Render, Styled, TestAppContext, Window, div, px};

    use super::row;

    struct Row;

    impl Render for Row {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            row(
                "Host".into(),
                div().debug_selector(|| "ctl".into()).w(px(200.)).h(px(24.)),
                &["host error".into(), "port error".into()],
                cx,
            )
        }
    }

    #[gpui_kit::test]
    fn row_stacks_errors_under_the_control(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, vcx) = cx.add_window_view(|_, _| Row);
        vcx.run_until_parked();
        let ctl = vcx.debug_bounds("ctl").unwrap();
        let (e0, e1) = (
            vcx.debug_bounds("row-error-0").unwrap(),
            vcx.debug_bounds("row-error-1").unwrap(),
        );
        assert!(e0.top() >= ctl.bottom() && e1.top() >= e0.bottom());
        assert_eq!(e0.left(), ctl.left());
    }
}
