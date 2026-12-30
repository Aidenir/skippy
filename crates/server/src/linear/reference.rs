/// A ticket the way a person points at it: `ABC-12`, or a link to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// The workspace in the link. The same identifier can exist in several workspaces.
    pub workspace: Option<String>,
    pub team: String,
    pub number: u32,
}

impl Reference {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let link = text.strip_prefix("https://").unwrap_or(text);
        let Some(path) = link.strip_prefix("linear.app/") else {
            return Self::from_identifier(text, None);
        };
        let mut parts = path.split(['/', '?', '#']);
        let workspace = parts.next()?;
        if parts.next() != Some("issue") {
            return None;
        }
        Self::from_identifier(parts.next()?, Some(workspace.to_owned()))
    }

    fn from_identifier(text: &str, workspace: Option<String>) -> Option<Self> {
        let (team, number) = text.split_once('-')?;
        let is_team = team.starts_with(|c: char| c.is_ascii_alphabetic())
            && team.chars().all(|c| c.is_ascii_alphanumeric());
        let is_number = number.chars().all(|c| c.is_ascii_digit());
        (is_team && is_number).then_some(())?;
        Some(Self {
            workspace,
            team: team.to_ascii_uppercase(),
            number: number.parse().ok()?,
        })
    }

    pub(super) fn fits(&self, url: &str) -> bool {
        self.workspace.as_ref().is_none_or(|workspace| {
            url.strip_prefix("https://linear.app/")
                .and_then(|path| path.split('/').next())
                .is_some_and(|other| other.eq_ignore_ascii_case(workspace))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> Option<(Option<String>, String, u32)> {
        Reference::parse(text).map(|found| (found.workspace, found.team, found.number))
    }

    #[test]
    fn identifiers_and_links_are_understood() {
        let plain = Some((None, "ABC".to_owned(), 12));
        assert_eq!(parsed("ABC-12"), plain);
        assert_eq!(parsed("  abc-12\n"), plain);
        let linked = Some((Some("acme".to_owned()), "ABC".to_owned(), 12));
        assert_eq!(
            parsed("https://linear.app/acme/issue/ABC-12/a-title"),
            linked
        );
        assert_eq!(parsed("linear.app/acme/issue/ABC-12#comment-1"), linked);
    }

    #[test]
    fn other_text_is_not_a_ticket() {
        for text in [
            "",
            "ABC",
            "ABC-",
            "-12",
            "12-12",
            "fix login-2 page",
            "ABC-12x",
            "ABC-99999999999",
            "https://linear.app/acme/project/ABC-12",
            "https://example.com/acme/issue/ABC-12",
        ] {
            assert_eq!(parsed(text), None, "{text}");
        }
    }
}
