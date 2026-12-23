//! Names wider than their cell, drawn through real CoreText and Metal off screen: two names that
//! differ only at the end must not draw the same.

use std::sync::Arc;

use gpui::{
    AppContext, Context, IntoElement, ParentElement, Render, Styled, StyledText, TextLayout,
    Window, div, px, size,
};
use rc_git_core::{Head, RefKind};
use rc_git_kit::fake::{branch, oid};
use rc_git_kit::platform::host_keys::MemoryHostKeyStore;

use crate::cut_text::{cut_path, is_cut, tooltip_text};
use crate::tests::panels_ink::{headless, open_window};
use crate::tests::support::{MAIN_COMMIT, headless_app, repo};

struct PathCell(&'static str);

impl Render for PathCell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .bg(gpui::white())
            .text_color(gpui::black())
            .child(cut_path(self.0).flex_1())
    }
}

fn drawn_path(path: &'static str, width: f32) -> Vec<u8> {
    let mut cx = headless_app();
    let window = cx
        .open_window(size(px(width), px(30.)), |_, cx| cx.new(|_| PathCell(path)))
        .unwrap();
    cx.run_until_parked();
    cx.capture_screenshot(window.into()).unwrap().into_raw()
}

#[test]
fn a_cut_path_keeps_its_file_name() {
    let [one, two] = [
        "crates/rc-git-app/src/history/detail/header/title-one.rs",
        "crates/rc-git-app/src/history/detail/header/title-two.rs",
    ]
    .map(|path| drawn_path(path, 160.));
    assert!(one != two, "the end of the file name shows");
}

#[test]
fn a_file_name_wider_than_the_cell_keeps_both_ends() {
    let [first, second, third] = [
        "a/quarterly-report-with-a-very-long-name-2025.csv",
        "a/quarterly-report-with-a-very-long-name-2025.txt",
        "a/yearlyyyy-report-with-a-very-long-name-2025.csv",
    ]
    .map(|path| drawn_path(path, 120.));
    assert!(first != second, "the end shows");
    assert!(first != third, "the start shows");
}

#[test]
fn a_cut_rename_keeps_both_file_names() {
    let [both, other_old, other_new] = [
        "crates/rc-git-app/src/one.rs \u{2192} crates/rc-git-kit/src/two.rs",
        "crates/rc-git-app/src/six.rs \u{2192} crates/rc-git-kit/src/two.rs",
        "crates/rc-git-app/src/one.rs \u{2192} crates/rc-git-kit/src/six.rs",
    ]
    .map(|path| drawn_path(path, 200.));
    assert!(both != other_old, "the old name shows");
    assert!(both != other_new, "the new name shows");
}

struct Label {
    width: f32,
    layout: Option<TextLayout>,
}

const LABEL: &str = "customer-feedback-export";

impl Render for Label {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let text = StyledText::new(LABEL);
        self.layout = Some(text.layout().clone());
        div()
            .w(px(self.width))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis_middle()
            .child(text)
    }
}

#[test]
fn a_label_counts_as_cut_only_where_it_does_not_fit() {
    for (width, cut) in [(80., true), (400., false)] {
        let mut cx = headless_app();
        let window = cx
            .open_window(size(px(500.), px(30.)), |_, cx| {
                cx.new(|_| Label {
                    width,
                    layout: None,
                })
            })
            .unwrap();
        cx.run_until_parked();
        let layout = window
            .update(&mut cx, |label, _, _| label.layout.clone())
            .unwrap()
            .unwrap();
        assert_eq!(is_cut(&layout, LABEL), cut, "{width} points wide");
    }
}

#[test]
fn a_tooltip_names_a_cut_label_before_its_note() {
    let note = Some("origin/main \u{2191}2 \u{2193}0");
    assert_eq!(
        tooltip_text(true, "feature", note).as_deref(),
        Some("feature\norigin/main \u{2191}2 \u{2193}0")
    );
    assert_eq!(
        tooltip_text(true, "feature", None).as_deref(),
        Some("feature")
    );
    assert_eq!(tooltip_text(false, "feature", note).as_deref(), note);
    assert_eq!(tooltip_text(false, "feature", None), None);
}

/// The compact window with `HEAD` on the branch `name`: its toolbar's pixels and its sidebar's.
fn drawn_window(name: &str) -> (Vec<[u8; 4]>, Vec<[u8; 4]>) {
    let repo = repo();
    {
        let mut state = repo.state();
        state.listing.refs = vec![branch(name, oid(MAIN_COMMIT), RefKind::LocalBranch)];
        state.head = Head {
            ref_name: Some(format!("refs/heads/{name}")),
            target: Some(oid(MAIN_COMMIT)),
            exact_ref_name: true,
        };
    }
    let (mut cx, shell) = headless(repo, Arc::new(MemoryHostKeyStore::new()));
    cx.update(|cx| cx.set_global(crate::style::CompactLayout(true)));
    let tab = open_window(&mut cx, &shell);
    cx.update(|cx| {
        tab.view.update(cx, |view, cx| {
            view.switch_mode(rc_git_kit::back_forward::ContentMode::History, cx);
        });
    });
    for _ in 0..3 {
        cx.run_until_parked();
    }
    let image = cx.capture_screenshot(tab.handle.into()).unwrap();
    let scale = image.width() / 1120;
    let toolbar = 38 * scale;
    let (bar, rest): (Vec<_>, Vec<_>) =
        image.enumerate_pixels().partition(|(_, y, _)| *y < toolbar);
    let sidebar = rest.into_iter().filter(|(x, _, _)| *x < 240 * scale);
    (
        bar.into_iter().map(|(_, _, pixel)| pixel.0).collect(),
        sidebar.map(|(_, _, pixel)| pixel.0).collect(),
    )
}

const LONG_BRANCH: &str = "customer-feedback-collection-and-reporting-dashboard-with-weekly-email-summaries-for-all-teams";

#[test]
fn long_branches_that_differ_at_the_end_look_different_in_the_sidebar() {
    let (_, export) = drawn_window(&format!("{LONG_BRANCH}-export"));
    let (_, import) = drawn_window(&format!("{LONG_BRANCH}-import"));
    assert_ne!(export, import);
}

#[test]
fn long_branches_that_differ_at_the_end_look_different_in_the_toolbar() {
    let (export, _) = drawn_window(&format!("{LONG_BRANCH}-export"));
    let (import, _) = drawn_window(&format!("{LONG_BRANCH}-import"));
    assert_ne!(export, import);
}
