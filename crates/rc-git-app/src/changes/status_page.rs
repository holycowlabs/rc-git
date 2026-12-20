//! The Local Changes status page the Fork layout puts above the Changes diff: the commits not
//! pushed to the upstream and the commits on the upstream and on the mainline not pulled yet,
//! each in a section a click folds. The commits and counts come from [`WorktreeStatusModel`]'s
//! two walks, the same reads the sidebar's worktree status block shows; an empty section is
//! not drawn.

use gpui::{
    AnyElement, Context, Div, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
};
use gpui_component::{ActiveTheme, Icon};
use rc_git_core::CommitSummary;
use rc_git_kit::worktree_status::{
    CommitLine, Comparison, WorktreeStatusModel, more_label, not_pulled_from, not_pulled_title,
    not_pushed_title,
};

use crate::icons::{Glyph, icon};
use crate::style;

const ROW_HEIGHT: gpui::Rems = style::zoomed(20.);
const AUTHOR_WIDTH: gpui::Rems = style::zoomed(120.);
const HASH_WIDTH: gpui::Rems = style::zoomed(64.);
const DATE_WIDTH: gpui::Rems = style::zoomed(120.);

/// One section's heading, its commits and the line under them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// `Not pushed (2)`.
    pub title: String,
    /// The commits listed, newest first.
    pub commits: Vec<CommitLine>,
    /// `and 12 more`, when not every commit is listed.
    pub more: Option<String>,
}

/// The page of one window.
pub struct StatusPage {
    model: Entity<WorktreeStatusModel>,
    folded: [bool; 3],
}

impl StatusPage {
    /// The page over `model`'s comparisons.
    pub fn new(model: Entity<WorktreeStatusModel>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        Self {
            model,
            folded: [false; 3],
        }
    }

    /// The sections with commits in them: not pushed, then not pulled from the upstream, then
    /// not pulled from the mainline.
    #[must_use]
    pub fn sections(&self, cx: &gpui::App) -> [Option<Section>; 3] {
        let model = self.model.read(cx);
        let not_pushed = model.upstream().and_then(|upstream| {
            section(
                not_pushed_title(upstream.counts.ahead, upstream.counts.complete),
                upstream,
                upstream.counts.ahead,
                &upstream.counts.ahead_commits,
            )
        });
        let [from_upstream, from_mainline] = not_pulled_from(model.upstream(), model.mainline())
            .map(|other| {
                other.and_then(|other| {
                    section(
                        not_pulled_title(
                            &other.short_name,
                            other.counts.behind,
                            other.counts.complete,
                        ),
                        other,
                        other.counts.behind,
                        &other.counts.behind_commits,
                    )
                })
            });
        [not_pushed, from_upstream, from_mainline]
    }

    fn render_section(&self, index: usize, section: Section, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let foreground = theme.foreground;
        let hover = theme.list_hover;
        let folded = self.folded[index];
        let glyph = if folded {
            Glyph::Collapsed
        } else {
            Glyph::Expanded
        };
        let header = div()
            .id(("status-section", index))
            .flex()
            .items_center()
            .gap(style::ROW_GAP)
            .h(ROW_HEIGHT)
            .px(style::MARGIN)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(
                Icon::new(icon(glyph))
                    .size(style::ICON_SIZE)
                    .text_color(muted),
            )
            .child(
                div()
                    .text_size(style::TEXT_BODY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(foreground)
                    .child(SharedString::from(section.title)),
            )
            .on_click(cx.listener(move |page, _, _, cx| {
                page.folded[index] = !page.folded[index];
                cx.notify();
            }));
        let rows = (!folded).then(|| {
            let lines = section
                .commits
                .into_iter()
                .map(|line| commit_row(line, foreground, muted));
            div()
                .flex()
                .flex_col()
                .children(lines)
                .when_some(section.more, |rows, more| {
                    rows.child(
                        div()
                            .h(ROW_HEIGHT)
                            .px(style::MARGIN + style::ICON_SIZE + style::ROW_GAP)
                            .text_size(style::TEXT_CAPTION)
                            .text_color(muted)
                            .child(SharedString::from(more)),
                    )
                })
        });
        div().flex().flex_col().child(header).children(rows)
    }
}

fn section(
    title: String,
    comparison: &Comparison,
    total: usize,
    commits: &[CommitSummary],
) -> Option<Section> {
    if total == 0 {
        return None;
    }
    let offset_at = rc_git_mac::local_utc_offset;
    Some(Section {
        title,
        commits: commits
            .iter()
            .map(|commit| CommitLine::new(commit, offset_at))
            .collect(),
        more: more_label(commits.len(), total, comparison.counts.complete),
    })
}

fn commit_row(line: CommitLine, foreground: gpui::Hsla, muted: gpui::Hsla) -> AnyElement {
    let cell = |text: String, width: gpui::Rems, color: gpui::Hsla| {
        div()
            .flex_none()
            .w(width)
            .truncate()
            .text_size(style::TEXT_CAPTION)
            .text_color(color)
            .child(SharedString::from(text))
    };
    div()
        .flex()
        .items_center()
        .gap(style::ROW_GAP)
        .h(ROW_HEIGHT)
        .px(style::MARGIN + style::ICON_SIZE + style::ROW_GAP)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(style::TEXT_BODY)
                .text_color(foreground)
                .child(SharedString::from(line.title)),
        )
        .child(cell(line.author, AUTHOR_WIDTH, muted))
        .child(
            cell(line.short_hash, HASH_WIDTH, muted)
                .font_family(style::MONOSPACE_FONT)
                .text_size(style::TEXT_MONOSPACE),
        )
        .child(cell(line.date, DATE_WIDTH, muted))
        .into_any_element()
}

impl Render for StatusPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sections: Vec<_> = self
            .sections(cx)
            .into_iter()
            .enumerate()
            .filter_map(|(index, section)| section.map(|section| (index, section)))
            .collect();
        if sections.is_empty() {
            return div().id("local-status").into_any_element();
        }
        let border = cx.theme().border;
        let rendered: Vec<_> = sections
            .into_iter()
            .map(|(index, section)| self.render_section(index, section, cx))
            .collect();
        div()
            .id("local-status")
            .flex()
            .flex_col()
            .max_h(gpui::relative(0.5))
            .overflow_y_scroll()
            .py(style::BAR_PADDING)
            .border_b(style::HAIRLINE)
            .border_color(border)
            .children(rendered)
            .into_any_element()
    }
}
