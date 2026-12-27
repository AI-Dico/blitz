//! User-agent stylesheets.

use std::hash::BuildHasher;
use std::sync::LazyLock;

use crate::DEFAULT_CSS;
use crate::url::DocumentUrl;
use style::media_queries::MediaList;
use style::servo_arc::Arc as ServoArc;
use style::stylesheets::{AllowImportRules, DocumentStyleSheet, Origin, Stylesheet};
use style::{context::QuirksMode, shared_lock::SharedRwLock};

use super::prefs::init_stylo_prefs;

/// A user-agent stylesheet, parsed with a read-only lock so that it can be shared between documents.
///
/// Documents with the same user-agent stylesheets (in the same order) also share Stylo's
/// cached user-agent cascade data. `@import` rules are ignored.
#[derive(Clone, Debug, PartialEq)]
pub struct UserAgentStylesheet(pub(crate) DocumentStyleSheet);

/// What `-blitz-` in quirks.css stands for. The sheet has predicates of its own, written as
/// `:state()`. Any page can write that too, so their names differ in each process.
static QUIRKS_STATE_PREFIX: LazyLock<String> = LazyLock::new(|| {
    let random = std::collections::hash_map::RandomState::new().hash_one(0u8);
    format!("-blitz-{random:016x}-")
});

/// The name of a predicate of the quirks sheet, if `state` is one.
pub(crate) fn quirks_state(state: &str) -> Option<&str> {
    // Most pages have none of these, so don't make the prefix for them.
    state
        .starts_with("-blitz-")
        .then(|| state.strip_prefix(QUIRKS_STATE_PREFIX.as_str()))?
}

impl UserAgentStylesheet {
    pub fn parse(css: &str) -> Self {
        // Pref-gated UA declarations must be enabled before parsing.
        init_stylo_prefs();

        let lock = SharedRwLock::read_only();
        let data = Stylesheet::from_str(
            css,
            DocumentUrl::default().url_extra_data(),
            Origin::UserAgent,
            ServoArc::new(lock.wrap(MediaList::empty())),
            lock,
            None,
            None,
            QuirksMode::NoQuirks,
            AllowImportRules::No,
        );
        Self(DocumentStyleSheet(ServoArc::new(data)))
    }

    /// The default user-agent stylesheet ([`DEFAULT_CSS`]), parsed once.
    pub fn default_sheet() -> Self {
        static SHEET: LazyLock<UserAgentStylesheet> =
            LazyLock::new(|| UserAgentStylesheet::parse(DEFAULT_CSS));
        SHEET.clone()
    }

    pub(crate) fn quirks_sheet() -> Self {
        static SHEET: LazyLock<UserAgentStylesheet> = LazyLock::new(|| {
            let css = include_str!("../../assets/quirks.css");
            UserAgentStylesheet::parse(&css.replace("-blitz-", &QUIRKS_STATE_PREFIX))
        });
        SHEET.clone()
    }

    pub fn sheet(&self) -> &DocumentStyleSheet {
        &self.0
    }
}
