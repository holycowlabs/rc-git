//! Names too long for their cell: a tooltip that spells a name out only while it is drawn cut.

use gpui::{AnyView, App, AppContext, EmptyView, TextLayout, Window};
use gpui_component::tooltip::Tooltip;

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
