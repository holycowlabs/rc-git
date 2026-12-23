//! Names too long for their cell: a path cut before its file name, and a tooltip that spells a
//! name out only while it is drawn cut.

use gpui::{
    AnyView, App, AppContext, Div, EmptyView, ParentElement, SharedString, Styled, TextLayout,
    Window, div,
};
use gpui_component::tooltip::Tooltip;
use rc_git_kit::change_tree::split_file_name;

const RENAME_ARROW: &str = " \u{2192} ";

/// `path` on one line: the folders give up their end first, so the file name stays whole until
/// it alone is wider than the cell, and then loses its middle. A rename's `old \u{2192} new`
/// shares the line between the two paths.
pub fn cut_path(path: &str) -> Div {
    let Some((old, new)) = path.split_once(RENAME_ARROW) else {
        return one_path(path);
    };
    div()
        .flex()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(one_path(old))
        .child(div().flex_none().child(RENAME_ARROW))
        .child(one_path(new))
}

fn one_path(path: &str) -> Div {
    let (folders, name) = split_file_name(path);
    div()
        .flex()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(SharedString::from(folders.to_owned())),
        )
        .child(
            div()
                .flex_none()
                .max_w_full()
                .overflow_hidden()
                .text_ellipsis_middle()
                .child(SharedString::from(name.to_owned())),
        )
}

/// Whether the text drawn in `layout` is shorter than `label`, which it was made from.
pub fn is_cut(layout: &TextLayout, label: &str) -> bool {
    layout.text() != label
}

/// What a name's tooltip says: `full` when the name is drawn `cut`, then `note`.
pub fn tooltip_text(cut: bool, full: &str, note: Option<&str>) -> Option<String> {
    let lines: Vec<&str> = cut.then_some(full).into_iter().chain(note).collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// A tooltip builder over [`tooltip_text`] for `label` drawn in `layout`; it draws nothing when
/// there is nothing to say.
pub fn name_tooltip(
    layout: TextLayout,
    label: String,
    full: String,
    note: Option<String>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| match tooltip_text(is_cut(&layout, &label), &full, note.as_deref()) {
        Some(text) => Tooltip::new(text).build(window, cx),
        None => cx.new(|_| EmptyView).into(),
    }
}
