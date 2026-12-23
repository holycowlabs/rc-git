//! The app's own light and dark themes, embedded from `assets/theme.json` and installed over
//! gpui-component's defaults at launch. Views still read every color from `cx.theme()`; this
//! module only decides which colors the theme holds, plus the text tone and the selection fill
//! the theme has no field of its own for.

use std::rc::Rc;

use anyhow::Context as _;
use gpui::{App, Hsla};
use gpui_component::{ActiveTheme, Theme, ThemeConfig, ThemeRegistry};

/// The embedded theme file: one light and one dark `ThemeConfig`.
const THEME_JSON: &str = include_str!("../assets/theme.json");
/// The light theme's name in [`THEME_JSON`].
const LIGHT: &str = "RCGit Light";
/// The dark theme's name in [`THEME_JSON`].
const DARK: &str = "RCGit Dark";

/// The app's two themes, parsed.
pub struct Themes {
    /// Used while the system appearance is light.
    pub light: Rc<ThemeConfig>,
    /// Used while the system appearance is dark.
    pub dark: Rc<ThemeConfig>,
}

/// Parses the embedded theme file.
///
/// # Errors
///
/// Fails when `assets/theme.json` is not a theme set, or lacks the light or the dark theme, or
/// either theme carries the wrong mode.
pub fn parse() -> anyhow::Result<Themes> {
    let mut registry = ThemeRegistry::default();
    registry
        .load_themes_from_str(THEME_JSON)
        .context("parsing crates/rc-git-app/assets/theme.json as a theme set")?;
    let find = |name: &str, dark: bool| -> anyhow::Result<Rc<ThemeConfig>> {
        let theme = registry.themes().get(name).cloned().with_context(|| {
            format!("crates/rc-git-app/assets/theme.json has no theme named {name:?}")
        })?;
        anyhow::ensure!(
            theme.mode.is_dark() == dark,
            "theme {name:?} in crates/rc-git-app/assets/theme.json has the wrong mode"
        );
        Ok(theme)
    };
    Ok(Themes {
        light: find(LIGHT, false)?,
        dark: find(DARK, true)?,
    })
}

/// Installs the app's themes for both appearances. Call after `gpui_component::init` and before
/// `Theme::sync_system_appearance`, which applies the one for the current appearance. The
/// syntax-highlight section is carried over from gpui-component's defaults, which the
/// theme file leaves alone.
pub fn install(cx: &mut App) {
    #[expect(
        clippy::expect_used,
        reason = "the theme file is embedded at build time; one that does not parse is a build \
                  defect the first launch must stop on"
    )]
    let themes = parse()
        .inspect_err(|error| crate::log::error(&format!("{error:#}")))
        .expect("the embedded theme file crates/rc-git-app/assets/theme.json must parse");
    let registry = ThemeRegistry::global(cx);
    let light = with_highlight(&themes.light, registry.default_light_theme());
    let dark = with_highlight(&themes.dark, registry.default_dark_theme());
    let theme = Theme::global_mut(cx);
    theme.light_theme = light;
    theme.dark_theme = dark;
}

/// `config` with `fallback`'s syntax-highlight section when it has none of its own.
fn with_highlight(config: &Rc<ThemeConfig>, fallback: &Rc<ThemeConfig>) -> Rc<ThemeConfig> {
    if config.highlight.is_some() {
        return Rc::clone(config);
    }
    let mut config = ThemeConfig::clone(config);
    config.highlight.clone_from(&fallback.highlight);
    Rc::new(config)
}

/// The third text tone, below `foreground` and `muted_foreground`: section headings, file
/// glyphs and other quiet labels. The theme keeps it in the table-header slot.
#[must_use]
pub fn tertiary(cx: &App) -> Hsla {
    tertiary_of(cx.theme())
}

/// [`tertiary`] read from `theme` directly.
#[must_use]
pub fn tertiary_of(theme: &Theme) -> Hsla {
    theme.table_head_foreground
}

/// A selected row's fill in a focused list while View ▸ Compact Layout is on: macOS's
/// `selectedContentBackgroundColor` with the default blue accent. Text on it is white.
#[must_use]
pub fn selection_fill(theme: &Theme) -> Hsla {
    if theme.mode.is_dark() {
        gpui::rgb(0x00_58_d0).into()
    } else {
        gpui::rgb(0x00_63_e1).into()
    }
}

/// A list row's background: [`selection_fill`] with white text when `lit` (selected in a
/// focused list, compact layout), the grey selection when only `selected`, else [`row_hover`].
pub fn row_fill(
    row: gpui::Stateful<gpui::Div>,
    selected: bool,
    lit: bool,
    compact: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    use gpui::{InteractiveElement as _, Styled as _};
    if lit {
        row.debug_selector(|| "selection-fill".to_owned())
            .bg(selection_fill(theme))
            .text_color(gpui::white())
    } else if selected {
        row.bg(theme.list_active)
    } else {
        row_hover(row, compact, theme.list_hover)
    }
}

/// A clickable row's pointing-hand cursor, or the arrow while View ▸ Compact Layout is on: a Mac
/// shows the hand over links only.
pub fn row_cursor<E: gpui::Styled>(row: E, compact: bool) -> E {
    if compact { row } else { row.cursor_pointer() }
}

/// A list row's `tint` under the pointer, or none while View ▸ Compact Layout is on, as Mac lists
/// do not tint a row under the pointer.
pub fn row_hover<E: gpui::InteractiveElement>(row: E, compact: bool, tint: Hsla) -> E {
    if compact {
        row
    } else {
        row.debug_selector(|| "row-hover".to_owned())
            .hover(move |style| gpui::Styled::bg(style, tint))
    }
}

/// A History ref badge in `color`: its fill (`color` faint) and its text. The compact layout moves
/// the text away from the fill's lightness (darker in the light theme, lighter in the dark),
/// as the badge colors alone fall under 4.5:1 on their own fill.
#[must_use]
pub fn badge_colors(color: Hsla, compact: bool, theme: &Theme) -> (Hsla, Hsla) {
    let fill = color.opacity(crate::style::BADGE_TINT);
    if !compact {
        return (fill, color);
    }
    let l = if theme.mode.is_dark() {
        color.l + (1. - color.l) * COMPACT_BADGE_TEXT_SHIFT
    } else {
        color.l * (1. - COMPACT_BADGE_TEXT_SHIFT)
    };
    (fill, Hsla { l, ..color })
}

/// How far a compact layout badge's text moves toward black (light theme) or white (dark theme).
const COMPACT_BADGE_TEXT_SHIFT: f32 = 0.2;

/// A badge's fill on [`selection_fill`]: white, faint enough that the row's blue shows through.
pub const SELECTED_BADGE_FILL: f32 = 0.22;

#[cfg(test)]
mod tests {
    use gpui::{Hsla, Rgba};
    use gpui_component::{Theme, ThemeColor, ThemeConfig};

    use super::parse;

    /// A color as the 8-bit channels and alpha the screen gets.
    fn bytes(color: Hsla) -> [f64; 4] {
        let rgba = Rgba::from(color);
        [rgba.r, rgba.g, rgba.b, rgba.a].map(|channel| (f64::from(channel) * 255.).round())
    }

    /// `top` painted over the opaque `ground`, rounded to 8 bits as the screen holds it.
    fn over(top: Hsla, ground: [f64; 3]) -> [f64; 3] {
        let [r, g, b, a] = bytes(top);
        let alpha = a / 255.;
        [r, g, b]
            .iter()
            .zip(ground)
            .map(|(channel, under)| (channel * alpha + under * (1. - alpha)).round())
            .collect::<Vec<_>>()
            .try_into()
            .unwrap_or([0.; 3])
    }

    fn opaque(color: Hsla) -> [f64; 3] {
        let [r, g, b, _] = bytes(color);
        [r, g, b]
    }

    fn luminance(color: [f64; 3]) -> f64 {
        let linear = |channel: f64| {
            let value = channel / 255.;
            if value <= 0.039_28 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color[0]) + 0.7152 * linear(color[1]) + 0.0722 * linear(color[2])
    }

    fn contrast(text: [f64; 3], ground: [f64; 3]) -> f64 {
        let (a, b) = (luminance(text), luminance(ground));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn applied(config: &std::rc::Rc<ThemeConfig>) -> Theme {
        let mut theme = Theme::default();
        theme.apply_config(config);
        theme
    }

    /// Every ground a row draws on: the content, the sidebar and a panel, each bare, hovered
    /// and selected.
    fn row_grounds(theme: &Theme) -> Vec<(&'static str, [f64; 3])> {
        let mut grounds = Vec::new();
        for (name, base) in [
            ("background", theme.background),
            ("sidebar", theme.sidebar),
            ("popover", theme.popover),
        ] {
            let base = opaque(base);
            grounds.push((name, base));
            grounds.push((name, over(theme.list_hover, base)));
            grounds.push((name, over(theme.list_active, base)));
        }
        grounds
    }

    fn assert_readable(mode: &str, label: &str, text: Hsla, grounds: &[(&str, [f64; 3])]) {
        for (ground, color) in grounds {
            let ratio = contrast(over(text, *color), *color);
            assert!(
                ratio >= 4.5,
                "{mode}: {label} on {ground} {color:?} is {ratio:.2}:1, under 4.5:1"
            );
        }
    }

    #[test]
    fn the_theme_file_holds_a_light_and_a_dark_theme() {
        let themes = parse().unwrap();
        assert!(!themes.light.mode.is_dark());
        assert!(themes.dark.mode.is_dark());
    }

    #[test]
    fn every_color_the_app_reads_is_set_and_parses() {
        let themes = parse().unwrap();
        for config in [&themes.light, &themes.dark] {
            let colors = &config.colors;
            let theme = applied(config);
            for (key, value, resolved) in [
                ("background", &colors.background, theme.background),
                ("foreground", &colors.foreground, theme.foreground),
                (
                    "muted.foreground",
                    &colors.muted_foreground,
                    theme.muted_foreground,
                ),
                (
                    "table.head.foreground",
                    &colors.table_head_foreground,
                    theme.table_head_foreground,
                ),
                ("border", &colors.border, theme.border),
                ("sidebar.background", &colors.sidebar, theme.sidebar),
                ("title_bar.background", &colors.title_bar, theme.title_bar),
                ("popover.background", &colors.popover, theme.popover),
                ("primary.background", &colors.primary, theme.primary),
                ("link", &colors.link, theme.link),
                ("ring", &colors.ring, theme.ring),
                (
                    "table.even.background",
                    &colors.table_even,
                    theme.table_even,
                ),
            ] {
                let value = value
                    .as_ref()
                    .unwrap_or_else(|| panic!("{}: {key} is not set", config.name));
                let parsed = gpui_component::try_parse_color(value).unwrap();
                assert_eq!(
                    parsed, resolved,
                    "{}: {key} {value} did not apply",
                    config.name
                );
            }
        }
    }

    #[test]
    fn the_base_colors_replace_the_defaults() {
        let themes = parse().unwrap();
        for (config, defaults) in [
            (&themes.light, ThemeColor::light()),
            (&themes.dark, ThemeColor::dark()),
        ] {
            let theme = applied(config);
            for (label, ours, theirs) in [
                ("red", theme.red, defaults.red),
                ("green", theme.green, defaults.green),
                ("yellow", theme.yellow, defaults.yellow),
                ("blue", theme.blue, defaults.blue),
                ("magenta", theme.magenta, defaults.magenta),
                ("cyan", theme.cyan, defaults.cyan),
            ] {
                assert_ne!(ours, theirs, "{}: base.{label} did not apply", config.name);
            }
        }
    }

    /// A file icon is a graphic, not text, so it needs 3:1 against the row it sits on (WCAG
    /// 1.4.11), on every ground a listing row takes: bare, hovered and selected.
    #[test]
    fn every_file_tint_reads_at_three_to_one_on_every_row_ground() {
        use rc_git_kit::file_icons::FileTint;
        let themes = parse().unwrap();
        for config in [&themes.light, &themes.dark] {
            let theme = applied(config);
            let mode = config.name.as_ref();
            for tint in [
                FileTint::Blue,
                FileTint::Green,
                FileTint::Yellow,
                FileTint::Orange,
                FileTint::Red,
                FileTint::Purple,
                FileTint::Pink,
                FileTint::Muted,
            ] {
                let color = crate::icons::file_tint(tint, &theme);
                for (ground, under) in row_grounds(&theme) {
                    let ratio = contrast(over(color, under), under);
                    assert!(
                        ratio >= 3.,
                        "{mode}: {tint:?} on {ground} {under:?} is {ratio:.2}:1, under 3:1"
                    );
                }
            }
        }
    }

    /// A ref glyph is a graphic too, so the branch, remote and tag tints each need 3:1 on every
    /// ground a ref row takes, and must differ from one another to tell the namespaces apart.
    #[test]
    fn every_ref_tint_reads_at_three_to_one_and_tells_namespaces_apart() {
        use rc_git_core::RefKind;
        let themes = parse().unwrap();
        for config in [&themes.light, &themes.dark] {
            let theme = applied(config);
            let mode = config.name.as_ref();
            let kinds = [
                RefKind::LocalBranch,
                RefKind::RemoteBranch,
                RefKind::Tag,
                RefKind::Other,
            ];
            let tints: Vec<Hsla> = kinds
                .iter()
                .map(|kind| crate::icons::ref_tint(*kind, &theme))
                .collect();
            for (kind, color) in kinds.iter().zip(&tints) {
                for (ground, under) in row_grounds(&theme) {
                    let ratio = contrast(over(*color, under), under);
                    assert!(
                        ratio >= 3.,
                        "{mode}: {kind:?} on {ground} {under:?} is {ratio:.2}:1, under 3:1"
                    );
                }
            }
            for (at, color) in tints.iter().enumerate() {
                for other in tints.iter().skip(at + 1) {
                    assert_ne!(color, other, "{mode}: two ref tints match");
                }
            }
        }
    }

    #[test]
    fn compact_ref_badges_read_at_four_and_a_half_to_one_on_every_row_ground() {
        let themes = parse().unwrap();
        for config in [&themes.light, &themes.dark] {
            let theme = applied(config);
            let mode = config.name.as_ref();
            for (label, color) in [
                ("blue", theme.blue),
                ("green", theme.green),
                ("magenta", theme.magenta),
                ("yellow", theme.yellow),
            ] {
                let (fill, text) = super::badge_colors(color, true, &theme);
                for (ground, under) in row_grounds(&theme) {
                    let badge = over(fill, under);
                    let ratio = contrast(over(text, badge), badge);
                    assert!(
                        ratio >= 4.5,
                        "{mode}: {label} badge on {ground} is {ratio:.2}:1, under 4.5:1"
                    );
                }
            }
        }
    }

    #[test]
    fn diff_text_and_line_numbers_read_at_four_and_a_half_to_one_on_changed_rows() {
        let themes = parse().unwrap();
        for config in [&themes.light, &themes.dark] {
            let theme = applied(config);
            let mode = config.name.as_ref();
            let base = opaque(theme.background);
            for (name, color) in [("added", theme.green), ("removed", theme.red)] {
                let band = over(color.opacity(crate::style::DIFF_TINT_OPACITY), base);
                let ground = [(name, band)];
                assert_readable(mode, "code", theme.foreground, &ground);
                assert_readable(mode, "line number", theme.muted_foreground, &ground);
                let word = over(color.opacity(crate::style::DIFF_WORD_OPACITY), band);
                assert_readable(mode, "changed word", theme.foreground, &[(name, word)]);
                let sign = contrast(over(color, band), band);
                assert!(sign >= 3., "{mode}: {name} sign is {sign:.2}:1, under 3:1");
            }
            let bar = [("hunk bar", over(theme.muted, base))];
            assert_readable(mode, "hunk header", theme.muted_foreground, &bar);
            assert_readable(mode, "hunk action", theme.link, &bar);
        }
    }

    #[test]
    fn rows_have_no_zebra() {
        let themes = parse().unwrap();
        for config in [&themes.light, &themes.dark] {
            let theme = applied(config);
            assert_eq!(theme.table_even, theme.table, "{}", config.name);
            assert_eq!(theme.list_even, theme.colors.list, "{}", config.name);
        }
    }

    #[test]
    fn text_reads_at_four_and_a_half_to_one_on_every_row_ground() {
        let themes = parse().unwrap();
        for config in [&themes.light, &themes.dark] {
            let theme = applied(config);
            let mode = config.name.as_ref();
            let rows = row_grounds(&theme);
            assert_readable(mode, "foreground", theme.foreground, &rows);
            assert_readable(mode, "muted foreground", theme.muted_foreground, &rows);
            let bare = [
                ("background", opaque(theme.background)),
                ("sidebar", opaque(theme.sidebar)),
                ("popover", opaque(theme.popover)),
            ];
            assert_readable(mode, "tertiary", theme.table_head_foreground, &bare);
            assert_readable(mode, "link", theme.link, &bare);
            for (label, color) in [
                ("red", theme.red),
                ("green", theme.green),
                ("yellow", theme.yellow),
                ("blue", theme.blue),
                ("magenta", theme.magenta),
                ("cyan", theme.cyan),
            ] {
                assert_readable(mode, label, color, &bare);
            }
            let button = contrast(opaque(theme.primary_foreground), opaque(theme.primary));
            assert!(
                button >= 4.5,
                "{mode}: primary button text is {button:.2}:1"
            );
        }
    }
}
