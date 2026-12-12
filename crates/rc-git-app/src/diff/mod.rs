//! The one diff view every pane draws a line diff with (`DiffRendering.swift`): History's diff
//! of a commit's file and the Changes pane's worktree diff.
//!
//! # What it draws
//!
//! A [`DiffView`] shows a [`DiffContent`]: nothing, a placeholder line (a binary or too-large
//! file, a load in flight, a failure), or hunks. Hunks are laid out by
//! [`rc_git_kit::diff_rows::rows`]: each hunk's `@@` header row, then one row per line, every
//! row the same height in a `uniform_list`, so only the rows on screen are ever built and a
//! lockfile-sized diff costs what one screenful costs. A line row carries, left to right:
//!
//! 1. the caller's optional prefix element ([`DiffView::set_prefix`]);
//! 2. the old and new line numbers (an added line has no old number, a removed one no new);
//! 3. the sign and the text, colored by kind (added green, removed red, context plain) over a
//!    tint of the same color, with the line-end marker ([`line_end_marker`]) when the line did
//!    not end in a plain `\n`. Header rows are muted.
//!
//! # Building on it (the Changes pane)
//!
//! - **Content.** [`DiffContent::for_blob`] turns a core [`BlobDiff`] into hunks or the
//!   placeholder `diff_text::placeholder` words; [`DiffContent::Placeholder`] carries anything
//!   else. [`DiffView::set_content`] replaces the content and scrolls to the top.
//! - **Row prefix.** [`DiffView::set_prefix`] takes a [`RowPrefix`] closure called for every
//!   row built, with a [`RowContext`] naming the row, its [`DiffRow`] and its hunk. It returns
//!   the element to draw first in that row: Changes puts a hunk tick box on header rows and an
//!   empty spacer of the same width on line rows, so the gutters stay aligned.
//! - **Clicks.** A press on a row selects it and emits [`DiffViewEvent::RowClicked`]; a press
//!   on a header row also emits [`DiffViewEvent::HeaderClicked`] with the hunk index, which is
//!   the hook for toggling a hunk. The hunk index of any row is the one
//!   [`rc_git_kit::diff_text::owning_hunk`] names; [`DiffView::owning_hunk`] calls it, so an
//!   action on any row of a hunk acts on that hunk. A secondary press selects the row and
//!   emits only `RowClicked`, so an owner's context menu knows the row it opened on.
//! - **Selection and copy.** A drag selects text from one character to another, across rows;
//!   shift-press extends it. ⌘C copies the selected code without line numbers, signs or `@@`
//!   header rows ([`rc_git_kit::diff_selection`]) and ⌘A selects every row.
//!
//! # Long lines
//!
//! [`WrapLines`], set app-wide from View > Wrap Lines or the path bar, picks how a line wider
//! than the pane draws; it is on until turned off. On, rows wrap to the pane's width in a
//! variable-height `list`, which still lays out only the rows on screen. Off, rows stay one
//! line high in the `uniform_list`, which scrolls sideways as far as the widest row
//! ([`rc_git_kit::diff_rows::widest_row`] names the one it measures), with a scrollbar on each
//! axis for a pointer that has no sideways wheel. Switching keeps the top row in view.
//!
//! # The path bar
//!
//! [`DiffView::path_bar`] is the bar an owner draws over the view: the file's path, then the
//! wrap toggle and the expand toggle. Both dispatch their menu action from the view's focus,
//! so the window's handler for [`ToggleDiffExpanded`] and the app's for [`ToggleWrapLines`]
//! answer them as they answer the View menu.
//!
//! Syntax colors are not drawn: the Swift diff had none either.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClipboardItem, Context, CursorStyle, EventEmitter, FocusHandle, Focusable,
    HighlightStyle, Hsla, InteractiveElement, IntoElement, ListHorizontalSizingBehavior,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, Render,
    SharedString, Styled, StyledText, TextLayout, Window, div, list, prelude::FluentBuilder,
    uniform_list,
};
use gpui_base::{SelectableText, TextSelection};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Icon, Selectable, Sizable};
use rc_git_core::bstr::ByteSlice;
use rc_git_core::{BlobDiff, DiffHunk, DiffLine, DiffLineKind};
use rc_git_kit::diff_rows::{DiffRow, header, rows, sign, widest_row};
use rc_git_kit::diff_selection::{DiffPoint, DiffSelection, selected_code};
use rc_git_kit::diff_text::{owning_hunk, placeholder};
use rc_git_kit::models::line_end_marker;

use crate::icons::{Glyph, icon};
use crate::list_rows::{RowScroll, WrapLines};
use crate::menus::{EXPAND_DIFF_TITLE, ToggleDiffExpanded, ToggleWrapLines, WRAP_LINES_TITLE};
use crate::style;

/// Bytes the sign takes before a line's code in its drawn text: one ASCII character.
const SIGN_WIDTH: usize = 1;

/// The expand toggle's tooltip while the diff fills the window.
const RESTORE_DIFF_TOOLTIP: &str = "Show the Panes Beside the Diff";

/// What a diff view shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DiffContent {
    /// Nothing at all.
    #[default]
    Empty,
    /// One centered line in place of the hunks.
    Placeholder(SharedString),
    /// The hunks of a text diff.
    Hunks(Arc<[DiffHunk]>),
}

impl DiffContent {
    /// The content for a core blob diff of the file at `path`: its hunks, or the placeholder
    /// line kit words for a binary, too-large or unchanged file.
    #[must_use]
    pub fn for_blob(diff: &BlobDiff, path: &str) -> Self {
        if let Some(line) = placeholder(diff, path) {
            return Self::Placeholder(line.into());
        }
        match diff {
            BlobDiff::Text { hunks } => Self::Hunks(hunks.clone().into()),
            BlobDiff::Binary { .. } | BlobDiff::TooLarge { .. } => Self::Empty,
        }
    }
}

/// What a diff view tells its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffViewEvent {
    /// A row was pressed.
    RowClicked {
        /// The row.
        row: usize,
        /// The hunk that owns it.
        hunk: usize,
    },
    /// A hunk's header row was pressed.
    HeaderClicked {
        /// The hunk.
        hunk: usize,
    },
}

/// One row as a [`RowPrefix`] sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowContext {
    /// The row's index in the view.
    pub row: usize,
    /// What the row is.
    pub info: DiffRow,
}

/// Builds the element drawn first in a row; see the module documentation.
pub type RowPrefix = Rc<dyn Fn(RowContext, &mut Window, &mut App) -> AnyElement>;

/// A line diff on screen. See the module documentation.
pub struct DiffView {
    content: DiffContent,
    rows: Arc<[DiffRow]>,
    /// The row the one-line list measures for its scroll width.
    widest: Option<usize>,
    prefix: Option<RowPrefix>,
    focus: FocusHandle,
    scroll: RowScroll,
    selection: Option<DiffSelection>,
    dragging: bool,
    /// The shaped text of each row on screen, keyed by row: what a press hit-tests.
    layouts: Rc<RefCell<HashMap<usize, TextLayout>>>,
    /// Rows handed to the list since creation: the "build only what is on screen" budget.
    built_rows: Rc<Cell<usize>>,
}

impl EventEmitter<DiffViewEvent> for DiffView {}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DiffView {
    /// An empty view.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            content: DiffContent::Empty,
            rows: Arc::new([]),
            widest: None,
            prefix: None,
            focus: cx.focus_handle(),
            scroll: RowScroll::new(0, cx),
            selection: None,
            dragging: false,
            layouts: Rc::default(),
            built_rows: Rc::default(),
        }
    }

    /// Shows `content`, dropping the selection and scrolling to the top. The same content
    /// again changes nothing, so a re-render of the owner keeps the scroll.
    pub fn set_content(&mut self, content: DiffContent, cx: &mut Context<Self>) {
        if content == self.content {
            return;
        }
        self.rows = match &content {
            DiffContent::Hunks(hunks) => rows(hunks).into(),
            DiffContent::Empty | DiffContent::Placeholder(_) => Arc::new([]),
        };
        self.content = content;
        self.widest = widest_row(self.hunks(), &self.rows);
        self.selection = None;
        self.dragging = false;
        self.scroll.reset(self.rows.len());
        cx.notify();
    }

    /// Draws `prefix` first in every row, or nothing first when `None`.
    pub fn set_prefix(&mut self, prefix: Option<RowPrefix>, cx: &mut Context<Self>) {
        self.prefix = prefix;
        cx.notify();
    }

    /// The content on screen.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "a pane may read it; tests cover it now")
    )]
    pub fn content(&self) -> &DiffContent {
        &self.content
    }

    /// How many rows the hunks lay out to.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "a pane may read it; tests cover it now")
    )]
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// The hunk that owns `row`, as `diff_text::owning_hunk` maps it; `None` past the end or
    /// without hunks.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "a pane may read it; tests cover it now")
    )]
    pub fn owning_hunk(&self, row: usize) -> Option<&DiffHunk> {
        owning_hunk(row, self.hunks())
    }

    /// The selected code, as ⌘C copies it.
    #[must_use]
    pub fn selected_text(&self) -> String {
        self.selection
            .map(|selection| selected_code(self.hunks(), &self.rows, &selection))
            .unwrap_or_default()
    }

    /// Copies the selected rows; nothing when none are.
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        let text = self.selected_text();
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Selects every row.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        if let Some(all) = DiffSelection::all(&self.rows) {
            self.selection = Some(all);
            cx.notify();
        }
    }

    /// How many rows have been built since the view was created.
    #[cfg(test)]
    pub(crate) fn built_rows(&self) -> usize {
        self.built_rows.get()
    }

    /// Both lists' scroll, for the tests that read where the rows are.
    #[cfg(test)]
    pub(crate) fn row_scroll(&self) -> &RowScroll {
        &self.scroll
    }

    fn hunks(&self) -> &[DiffHunk] {
        match &self.content {
            DiffContent::Hunks(hunks) => hunks,
            DiffContent::Empty | DiffContent::Placeholder(_) => &[],
        }
    }

    fn line(&self, hunk: usize, line: usize) -> Option<&DiffLine> {
        self.hunks().get(hunk)?.lines.get(line)
    }

    /// The point under `position` on `row`: a column into the row's code, the sign cell
    /// counting as column 0. A header row, or a row not laid out yet, gives column 0.
    fn point_at(&self, row: usize, position: Point<Pixels>) -> DiffPoint {
        let layouts = self.layouts.borrow();
        let column =
            layouts
                .get(&row)
                .map_or(0, |layout| match layout.index_for_position(position) {
                    Ok(index) | Err(index) => index.saturating_sub(SIGN_WIDTH),
                });
        DiffPoint { row, column }
    }

    fn selection_in(&self, row: usize, line: &DiffLine) -> Option<Range<usize>> {
        self.selection?.within(row, line.text.to_str_lossy().len())
    }

    pub(crate) fn press(&mut self, row: usize, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(info) = self.rows.get(row).copied() else {
            return;
        };
        let point = self.point_at(row, event.position);
        self.selection = Some(match self.selection {
            Some(DiffSelection { anchor, .. }) if event.modifiers.shift => DiffSelection {
                anchor,
                head: point,
            },
            Some(_) | None => DiffSelection::at(point),
        });
        self.dragging = true;
        cx.emit(DiffViewEvent::RowClicked {
            row,
            hunk: info.hunk(),
        });
        if let DiffRow::Header { hunk } = info {
            cx.emit(DiffViewEvent::HeaderClicked { hunk });
        }
        cx.notify();
    }

    /// A secondary press: selects the whole row unless the selection already covers it, and
    /// names the row to the owner, whose context menu acts on its hunk. It never toggles a hunk.
    pub(crate) fn context_press(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(info) = self.rows.get(row).copied() else {
            return;
        };
        let covered = self
            .selection
            .is_some_and(|selection| !selection.is_empty() && selection.rows().contains(&row));
        if !covered {
            self.selection = Some(DiffSelection {
                anchor: DiffPoint { row, column: 0 },
                head: DiffPoint {
                    row,
                    column: usize::MAX,
                },
            });
        }
        cx.emit(DiffViewEvent::RowClicked {
            row,
            hunk: info.hunk(),
        });
        cx.notify();
    }

    fn dragged(&mut self, row: usize, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.dragging || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let point = self.point_at(row, event.position);
        if let Some(selection) = self.selection.as_mut()
            && selection.head != point
        {
            selection.head = point;
            cx.notify();
        }
    }

    fn render_row(&self, row: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(info) = self.rows.get(row).copied() else {
            return div().into_any_element();
        };
        let colors = RowColors::current(cx);
        let prefix = self
            .prefix
            .as_ref()
            .map(|prefix| prefix(RowContext { row, info }, window, cx));
        let wraps = self.scroll.wraps();
        let (old, new, body, tint) = match info {
            DiffRow::Header { hunk } => {
                let text = self.hunks().get(hunk).map(header).unwrap_or_default();
                (None, None, header_body(text, colors.muted, wraps), None)
            }
            DiffRow::Line {
                hunk,
                line,
                old,
                new,
            } => {
                let Some(line) = self.line(hunk, line) else {
                    return div().into_any_element();
                };
                let color = colors.of(line.kind);
                let tint = (line.kind != DiffLineKind::Context).then_some(color);
                let text = line_text(line, color, &colors, self.selection_in(row, line));
                self.layouts.borrow_mut().insert(row, text.layout().clone());
                (old, new, line_body(text, color, wraps), tint)
            }
        };
        div()
            .id(row)
            .flex()
            .flex_none()
            .w_full()
            .when(!wraps, Styled::whitespace_nowrap)
            .font_family(style::MONOSPACE_FONT)
            .text_size(style::TEXT_MONOSPACE)
            .when_some(tint, |div, tint| {
                div.bg(tint.opacity(style::DIFF_TINT_OPACITY))
            })
            .when(matches!(info, DiffRow::Line { .. }), |div| {
                div.cursor(CursorStyle::IBeam)
            })
            .children(prefix)
            .child(number(old, colors.gutter, tint))
            .child(number(new, colors.gutter, tint))
            .child(body)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event, window, cx| {
                    TextSelection::clear(window, cx);
                    this.press(row, event, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| this.context_press(row, cx)),
            )
            .on_mouse_move(cx.listener(move |this, event, _, cx| this.dragged(row, event, cx)))
            .into_any_element()
    }

    /// The bar an owner draws over the view: `path`, then the wrap and expand toggles.
    /// `expanded` is whether the owner shows the diff across the whole window.
    pub fn path_bar(&self, path: Option<SharedString>, expanded: bool, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let wraps = WrapLines::on(cx);
        let wrap_focus = self.focus.clone();
        let expand_focus = self.focus.clone();
        let (expand_glyph, expand_tip) = if expanded {
            (Glyph::RestoreDiff, RESTORE_DIFF_TOOLTIP)
        } else {
            (Glyph::ExpandDiff, EXPAND_DIFF_TITLE)
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(style::ROW_GAP)
            .pl(style::MARGIN)
            .pr(style::BAR_PADDING)
            .h(style::pixels(style::LIST_ROW_HEIGHT, cx) + style::BAR_PADDING * 2.)
            .border_b(style::HAIRLINE)
            .border_color(theme.border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(style::TEXT_CAPTION)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .children(path.map(|path| SelectableText::new("diff-path", path))),
            )
            .child(
                Button::new("diff-wrap-lines")
                    .xsmall()
                    .ghost()
                    .icon(Icon::new(icon(Glyph::WrapLines)))
                    .selected(wraps)
                    .tooltip(WRAP_LINES_TITLE)
                    .on_click(move |_, window, cx| {
                        wrap_focus.dispatch_action(&ToggleWrapLines, window, cx);
                    }),
            )
            .child(
                Button::new("diff-expand")
                    .xsmall()
                    .ghost()
                    .icon(Icon::new(icon(expand_glyph)))
                    .selected(expanded)
                    .tooltip(expand_tip)
                    .on_click(move |_, window, cx| {
                        expand_focus.dispatch_action(&ToggleDiffExpanded, window, cx);
                    }),
            )
            .into_any_element()
    }

    fn render_placeholder(text: SharedString, cx: &Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(style::MARGIN)
            .text_size(style::TEXT_BODY)
            .text_color(cx.theme().muted_foreground)
            .child(text)
            .into_any_element()
    }
}

/// The diff colors of the active theme.
#[derive(Debug, Clone, Copy)]
struct RowColors {
    foreground: Hsla,
    muted: Hsla,
    gutter: Hsla,
    added: Hsla,
    removed: Hsla,
    selection: Hsla,
}

impl RowColors {
    fn current(cx: &App) -> Self {
        let theme = cx.theme();
        Self {
            foreground: theme.foreground,
            muted: theme.muted_foreground,
            gutter: crate::theme::tertiary(cx),
            added: theme.green,
            removed: theme.red,
            selection: theme.selection,
        }
    }

    fn of(&self, kind: DiffLineKind) -> Hsla {
        match kind {
            DiffLineKind::Context => self.foreground,
            DiffLineKind::Added => self.added,
            DiffLineKind::Removed => self.removed,
        }
    }
}

fn number(value: Option<u32>, color: Hsla, tint: Option<Hsla>) -> impl IntoElement {
    div()
        .w(style::DIFF_NUMBER_WIDTH)
        .flex_none()
        .self_stretch()
        .flex()
        .justify_end()
        .pr(style::ROW_GAP)
        .text_color(color)
        .when_some(tint, |cell, tint| {
            cell.bg(tint.opacity(style::DIFF_GUTTER_TINT_OPACITY))
        })
        .children(value.map(|value| SharedString::from(value.to_string())))
}

/// The text cell after the gutters. Wrapping, it takes the rest of the row and may shrink to
/// it; one-line, it is as wide as its text, which the list scrolls to.
fn body_cell(wraps: bool) -> gpui::Div {
    div()
        .pl(style::ROW_GAP)
        .when(wraps, |div| div.flex_1().min_w_0())
        .when(!wraps, Styled::flex_none)
}

fn header_body(text: String, color: Hsla, wraps: bool) -> AnyElement {
    body_cell(wraps)
        .text_color(color)
        .child(SharedString::from(text))
        .into_any_element()
}

/// The sign and text, then the line-end marker in muted: one run of text, so a wrapped line
/// breaks through the marker like any other word. `selected` is a byte range of the code.
fn line_text(
    line: &DiffLine,
    color: Hsla,
    colors: &RowColors,
    selected: Option<Range<usize>>,
) -> StyledText {
    let mut text = format!("{}{}", sign(line.kind), line.text.to_str_lossy());
    let mut highlights = Vec::new();
    if let Some(range) = selected {
        highlights.push((
            range.start + SIGN_WIDTH..range.end + SIGN_WIDTH,
            HighlightStyle {
                color: Some(color),
                background_color: Some(colors.selection.opacity(style::SELECTION_OPACITY)),
                ..HighlightStyle::default()
            },
        ));
    }
    if let Some(marker) = line_end_marker(line.eol) {
        let start = text.len();
        text.push_str(marker);
        highlights.push((
            start..text.len(),
            HighlightStyle {
                color: Some(colors.muted),
                ..HighlightStyle::default()
            },
        ));
    }
    StyledText::new(text).with_highlights(highlights)
}

fn line_body(text: StyledText, color: Hsla, wraps: bool) -> AnyElement {
    body_cell(wraps)
        .text_color(color)
        .child(text)
        .into_any_element()
}

impl Render for DiffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scroll.follow(WrapLines::on(cx), window.rem_size());
        self.layouts.borrow_mut().clear();
        let body = match &self.content {
            DiffContent::Empty => div().into_any_element(),
            DiffContent::Placeholder(text) => Self::render_placeholder(text.clone(), cx),
            DiffContent::Hunks(_) if self.scroll.wraps() => list(
                self.scroll.wrapped().clone(),
                cx.processor(move |this, row: usize, window, cx| {
                    this.built_rows.set(this.built_rows.get() + 1);
                    this.render_row(row, window, cx)
                }),
            )
            .size_full()
            .into_any_element(),
            DiffContent::Hunks(_) => uniform_list(
                "diff-rows",
                self.rows.len(),
                cx.processor(move |this, range: Range<usize>, window, cx| {
                    this.built_rows.set(this.built_rows.get() + range.len());
                    let mut rows = Vec::with_capacity(range.len());
                    for row in range {
                        rows.push(this.render_row(row, window, cx));
                    }
                    rows
                }),
            )
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .with_width_from_item(self.widest)
            .track_scroll(self.scroll.one_line())
            .size_full()
            .into_any_element(),
        };
        let scrollbar = match &self.content {
            DiffContent::Hunks(_) => Some(self.scroll.scrollbar()),
            DiffContent::Empty | DiffContent::Placeholder(_) => None,
        };
        div()
            .id("diff-view")
            .key_context("DiffView")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .on_action(
                cx.listener(|this, _: &gpui_component::input::Copy, window, cx| {
                    if TextSelection::has_selection(window, cx) {
                        cx.propagate();
                    } else {
                        this.copy(cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &gpui_component::input::SelectAll, _, cx| {
                    this.select_all(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = false),
            )
            .child(body)
            .children(scrollbar)
    }
}
