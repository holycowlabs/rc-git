//! The Settings window (`SettingsWindowController`): what a new build does, the screen new
//! tabs open on, the GitHub accounts ([`GitHubAccountsPane`]), then the ssh hosts whose keys
//! the user approved in the app, with Remove. Removing a host is how a legitimately rotated key
//! is recovered from: the next fetch from that host offers the trust sheet again. Kit's
//! [`ApprovedHostsModel`] owns the list and the removal; this view only shows it.

use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::{
    AppContext, ClickEvent, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
};
use gpui_component::ActiveTheme;
use gpui_component::button::Button;
use gpui_component::checkbox::Checkbox;
use gpui_component::{Disableable, h_flex, v_flex};
use rc_git_kit::back_forward::ContentMode;
use rc_git_kit::github::accounts::GitHubAccounts;
use rc_git_kit::new_build::{NewBuildAction, NewBuildPreference};
use rc_git_kit::platform::api_tokens::ApiTokenStore;
use rc_git_kit::platform::host_keys::{ApprovedHostsModel, HostKeyStore};
use rc_git_kit::platform::stores::{DefaultScreenPreference, SharedSettings};

use crate::github_accounts::GitHubAccountsPane;
use crate::style;

/// What Settings says when no host is approved.
pub const NO_HOSTS: &str = "No host keys approved in RCGit.";

/// The note under the heading.
pub const HOSTS_NOTE: &str = "Keys you trusted in RCGit, per host. Remove a host after its key \
                              was rotated: the next fetch asks you to approve the new key. Keys \
                              in known_hosts are managed with ssh, not here.";

/// The new-build checkbox: checked relaunches into a new build by itself, unchecked shows a
/// banner with Update.
pub const RELAUNCH_LABEL: &str = "Relaunch automatically when a new build is installed";

/// A released build's update checkbox: checked asks GitHub for a newer release after launch and
/// daily, unchecked only on Check for Updates….
pub const CHECK_FOR_UPDATES_LABEL: &str = "Check for updates automatically";

/// The default-screen checkbox: checked opens a tab with no remembered screen on History,
/// unchecked on Files.
pub const HISTORY_FIRST_LABEL: &str = "Open new tabs on History instead of Files";

/// The Settings window's content.
pub struct SettingsView {
    new_builds: NewBuildPreference,
    update_checks: rc_git_kit::release_update::AutomaticChecks,
    default_screen: DefaultScreenPreference,
    github: Entity<GitHubAccountsPane>,
    hosts: ApprovedHostsModel<Arc<dyn HostKeyStore>>,
    selected: BTreeSet<usize>,
}

impl SettingsView {
    /// Settings over the app's settings store (new-build action, default screen), host-key
    /// store, GitHub account records and token store.
    pub fn new(
        settings: SharedSettings,
        store: Arc<dyn HostKeyStore>,
        accounts: GitHubAccounts,
        tokens: Arc<dyn ApiTokenStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            new_builds: NewBuildPreference::new(Arc::clone(&settings)),
            update_checks: rc_git_kit::release_update::AutomaticChecks::new(Arc::clone(&settings)),
            default_screen: DefaultScreenPreference::new(settings),
            github: cx.new(|_| GitHubAccountsPane::new(accounts, tokens)),
            hosts: ApprovedHostsModel::new(store),
            selected: BTreeSet::new(),
        }
    }

    /// Saves what a new build does: relaunch when `relaunch`, else the banner.
    pub fn set_relaunch(&mut self, relaunch: bool, cx: &mut Context<Self>) {
        let action = if relaunch {
            NewBuildAction::Relaunch
        } else {
            NewBuildAction::Banner
        };
        if let Err(error) = self.new_builds.set(action) {
            crate::log::error(&error.to_string());
        }
        cx.notify();
    }

    /// Saves whether a released build checks for updates by itself.
    pub fn set_update_checks(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Err(error) = self.update_checks.set(on) {
            crate::log::error(&error.to_string());
        }
        cx.notify();
    }

    /// Saves the screen a tab with no remembered screen opens on: History when `history`, else
    /// Files.
    pub fn set_history_first(&mut self, history: bool, cx: &mut Context<Self>) {
        let mode = if history {
            ContentMode::History
        } else {
            ContentMode::Files
        };
        if let Err(error) = self.default_screen.set(mode) {
            crate::log::error(&error.to_string());
        }
        cx.notify();
    }

    /// Whether relaunching now would lose work in progress: a GitHub sign-in on screen.
    #[must_use]
    pub fn is_busy(&self, cx: &gpui::App) -> bool {
        self.github.read(cx).is_signing_in()
    }

    /// The GitHub accounts pane.
    #[cfg(test)]
    pub(crate) fn github(&self) -> &Entity<GitHubAccountsPane> {
        &self.github
    }

    /// The hosts on screen, sorted.
    #[cfg(test)]
    pub(crate) fn hosts(&self) -> Vec<String> {
        self.hosts
            .rows()
            .iter()
            .map(|row| row.host.clone())
            .collect()
    }

    /// Re-reads the approvals: a repository window may have approved a host since Settings was
    /// last shown.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.hosts.reload();
        self.selected.clear();
        self.github.update(cx, GitHubAccountsPane::reload);
        cx.notify();
    }

    /// Selects row `index` alone, or with ⌘ or ⇧ adds it to the selection or takes it out.
    pub fn select(&mut self, index: usize, extend: bool, cx: &mut Context<Self>) {
        if !extend {
            self.selected.clear();
            self.selected.insert(index);
        } else if !self.selected.remove(&index) {
            self.selected.insert(index);
        }
        cx.notify();
    }

    /// Remove: forgets the selected hosts. A store that refused a write is said in a prompt;
    /// the list shows what the store holds either way.
    pub fn remove_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen: Vec<usize> = self.selected.iter().copied().collect();
        self.selected.clear();
        if let Err(error) = self.hosts.remove(&chosen) {
            drop(window.prompt(
                gpui::PromptLevel::Warning,
                "Could not remove the host key",
                Some(&error.to_string()),
                &["OK"],
                cx,
            ));
        }
        cx.notify();
    }

    fn clicked(&mut self, index: usize, event: &ClickEvent, cx: &mut Context<Self>) {
        let modifiers = event.modifiers();
        self.select(index, modifiers.platform || modifiers.shift, cx);
    }

    fn render_rows(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let theme = cx.theme();
        let (border, active, muted) = (theme.border, theme.list_active, theme.muted_foreground);
        let mut list = div()
            .id("approved-hosts")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .border(style::HAIRLINE)
            .border_color(border)
            .child(
                h_flex()
                    .px(style::ROW_GAP)
                    .h(style::LIST_ROW_HEIGHT)
                    .border_b(style::HAIRLINE)
                    .border_color(border)
                    .text_size(style::TEXT_CAPTION)
                    .text_color(muted)
                    .child(div().w(style::SETTINGS_HOST_WIDTH).child("Host"))
                    .child(div().flex_1().child("Fingerprint")),
            );
        for (index, row) in self.hosts.rows().iter().enumerate() {
            let selected = self.selected.contains(&index);
            list = list.child(
                h_flex()
                    .id(("host", index))
                    .px(style::ROW_GAP)
                    .h(style::LIST_ROW_HEIGHT)
                    .text_size(style::TEXT_BODY)
                    .when(selected, |row| row.bg(active))
                    .child(
                        div()
                            .w(style::SETTINGS_HOST_WIDTH)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(SharedString::from(row.host.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .font_family(style::MONOSPACE_FONT)
                            .text_size(style::TEXT_CAPTION)
                            .child(SharedString::from(row.fingerprint.clone())),
                    )
                    .on_click(
                        cx.listener(move |this, event, _, cx| this.clicked(index, event, cx)),
                    ),
            );
        }
        list
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (background, foreground, muted) =
            (theme.background, theme.foreground, theme.muted_foreground);
        let empty = self.hosts.rows().is_empty();
        let nothing_selected = self.selected.is_empty();
        let rows = self.render_rows(cx);
        let relaunches = self.new_builds.action() == NewBuildAction::Relaunch;
        let released = crate::update::BuildInfo::build(cx)
            .is_some_and(|build| build.channel == rc_git_kit::app_build::Channel::Release);
        let checks = self.update_checks.enabled();
        let history_first = self.default_screen.screen() == ContentMode::History;
        v_flex()
            .size_full()
            .gap(style::BAR_PADDING)
            .p(style::MARGIN * 2.)
            .pt(style::TOOLBAR_HEIGHT)
            .bg(background)
            .text_color(foreground)
            .child(
                div()
                    .text_size(style::TEXT_BODY)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(if released { "Updates" } else { "New Builds" }),
            )
            .child(if released {
                Checkbox::new("check-for-updates")
                    .label(CHECK_FOR_UPDATES_LABEL)
                    .checked(checks)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.set_update_checks(*checked, cx);
                    }))
            } else {
                Checkbox::new("relaunch-new-build")
                    .label(RELAUNCH_LABEL)
                    .checked(relaunches)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.set_relaunch(*checked, cx);
                    }))
            })
            .child(
                div()
                    .pt(style::MARGIN)
                    .text_size(style::TEXT_BODY)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child("Tabs"),
            )
            .child(
                Checkbox::new("history-first")
                    .label(HISTORY_FIRST_LABEL)
                    .checked(history_first)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.set_history_first(*checked, cx);
                    })),
            )
            .child(div().pt(style::MARGIN).child(self.github.clone()))
            .child(
                div()
                    .pt(style::MARGIN)
                    .text_size(style::TEXT_BODY)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child("Approved SSH Host Keys"),
            )
            .child(
                div()
                    .text_size(style::TEXT_CAPTION)
                    .text_color(muted)
                    .child(HOSTS_NOTE),
            )
            .child(rows)
            .child(
                h_flex()
                    .child(
                        div()
                            .flex_1()
                            .text_size(style::TEXT_CAPTION)
                            .text_color(muted)
                            .when(empty, |note| note.child(NO_HOSTS)),
                    )
                    .child(
                        Button::new("remove-host")
                            .label("Remove")
                            .disabled(nothing_selected)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.remove_selected(window, cx);
                            })),
                    ),
            )
    }
}
