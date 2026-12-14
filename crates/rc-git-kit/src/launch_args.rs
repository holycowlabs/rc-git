//! The app's command line: the repositories to open and `--config-path <dir>`. Every other
//! word starting with `-` is dropped, as macOS and Xcode pass flags of their own.

/// The flag naming the folder that holds this instance's settings.
pub const CONFIG_PATH: &str = "--config-path";

/// What the app was launched with.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LaunchArgs {
    /// The `--config-path` value, as given.
    pub config_path: Option<String>,
    /// The repositories to open, in order.
    pub repositories: Vec<String>,
}

impl LaunchArgs {
    /// Reads `arguments`, the program name already skipped. `--config-path <dir>` and
    /// `--config-path=<dir>` both work.
    ///
    /// # Errors
    /// The message naming the flag when it has no value or comes twice.
    pub fn parse(arguments: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut parsed = Self::default();
        let mut words = arguments.into_iter();
        while let Some(word) = words.next() {
            let value = if word == CONFIG_PATH {
                words
                    .next()
                    .filter(|value| !value.is_empty() && !value.starts_with('-'))
                    .ok_or_else(|| format!("{CONFIG_PATH} needs a folder"))?
            } else if let Some(value) = word.strip_prefix(&format!("{CONFIG_PATH}=")) {
                if value.is_empty() {
                    return Err(format!("{CONFIG_PATH} needs a folder"));
                }
                value.to_owned()
            } else {
                if !word.starts_with('-') {
                    parsed.repositories.push(word);
                }
                continue;
            };
            if parsed.config_path.replace(value).is_some() {
                return Err(format!("{CONFIG_PATH} given more than once"));
            }
        }
        Ok(parsed)
    }

    /// The arguments a relaunched build needs to start with the same settings.
    #[must_use]
    pub fn relaunch_args(&self) -> Vec<String> {
        self.config_path
            .iter()
            .flat_map(|path| [CONFIG_PATH.to_owned(), path.clone()])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(words: &[&str]) -> Result<LaunchArgs, String> {
        LaunchArgs::parse(words.iter().map(|word| (*word).to_owned()))
    }

    #[test]
    fn bare_paths_are_repositories_and_other_flags_are_dropped() {
        let parsed = parse(&["/repo/one", "-NSDocumentRevisionsDebugMode", "/repo/two"]).unwrap();

        assert_eq!(parsed.repositories, ["/repo/one", "/repo/two"]);
        assert_eq!(parsed.config_path, None);
        assert!(parsed.relaunch_args().is_empty());
    }

    #[test]
    fn the_config_path_is_taken_out_in_both_forms() {
        let spaced = parse(&["--config-path", "/scratch/one", "/repo"]).unwrap();
        let joined = parse(&["/repo", "--config-path=/scratch/one"]).unwrap();

        for parsed in [spaced, joined] {
            assert_eq!(parsed.config_path.as_deref(), Some("/scratch/one"));
            assert_eq!(parsed.repositories, ["/repo"]);
            assert_eq!(parsed.relaunch_args(), ["--config-path", "/scratch/one"]);
        }
    }

    #[test]
    fn a_config_path_with_no_folder_is_refused() {
        for words in [
            &["--config-path"][..],
            &["--config-path", "--other"],
            &["--config-path="],
        ] {
            assert_eq!(parse(words), Err("--config-path needs a folder".to_owned()));
        }
    }

    #[test]
    fn a_second_config_path_is_refused() {
        assert_eq!(
            parse(&["--config-path=/a", "--config-path", "/b"]),
            Err("--config-path given more than once".to_owned())
        );
    }
}
