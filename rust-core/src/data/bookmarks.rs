//! Bookmark records, validation, and ordering.
use super::{
    library::LibraryError,
    validation::{clean_text, validate_record_id, validate_web_url},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const MAX_BOOKMARKS: usize = 20_000;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bookmark {
    pub id: String,
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub folder: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BookmarkStore(Vec<Bookmark>);

impl BookmarkStore {
    pub fn as_slice(&self) -> &[Bookmark] {
        &self.0
    }

    /// Find a saved page by its canonical URL.
    pub fn by_url(&self, url: &str) -> Option<&Bookmark> {
        self.0.iter().find(|bookmark| bookmark.url == url)
    }

    /// Validate records loaded from disk and normalize display-only text.
    pub fn validate_and_normalize(&mut self) -> Result<(), LibraryError> {
        if self.0.len() > MAX_BOOKMARKS {
            return Err(LibraryError::LimitReached);
        }
        let mut ids = BTreeSet::new();
        for bookmark in &mut self.0 {
            validate_record_id(&bookmark.id)?;
            validate_web_url(&bookmark.url)?;
            if !ids.insert(bookmark.id.clone()) {
                return Err(LibraryError::DuplicateId);
            }
            bookmark.title = clean_text(&bookmark.title, 300);
            bookmark.folder = bookmark
                .folder
                .take()
                .map(|value| clean_text(&value, 120))
                .filter(|value| !value.is_empty());
        }
        Ok(())
    }
    pub fn add(&mut self, bookmark: Bookmark) -> Result<(), LibraryError> {
        validate_record_id(&bookmark.id)?;
        validate_web_url(&bookmark.url)?;
        if self.0.len() >= MAX_BOOKMARKS {
            return Err(LibraryError::LimitReached);
        }
        if self.0.iter().any(|existing| existing.id == bookmark.id) {
            return Err(LibraryError::DuplicateId);
        }
        self.0.push(Bookmark {
            title: clean_text(&bookmark.title, 300),
            folder: bookmark
                .folder
                .map(|value| clean_text(&value, 120))
                .filter(|value| !value.is_empty()),
            ..bookmark
        });
        Ok(())
    }
    /// Replace a bookmark in place, preserving its position and stable ID.
    pub fn update(&mut self, bookmark: Bookmark) -> Result<(), LibraryError> {
        validate_record_id(&bookmark.id)?;
        validate_web_url(&bookmark.url)?;
        let existing = self.0.iter_mut().find(|entry| entry.id == bookmark.id)
            .ok_or(LibraryError::NotFound)?;
        *existing = Bookmark {
            title: clean_text(&bookmark.title, 300),
            folder: bookmark.folder
                .map(|value| clean_text(&value, 120))
                .filter(|value| !value.is_empty()),
            ..bookmark
        };
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Result<Bookmark, LibraryError> {
        let index = self
            .0
            .iter()
            .position(|entry| entry.id == id)
            .ok_or(LibraryError::NotFound)?;
        Ok(self.0.remove(index))
    }
    pub fn reorder(&mut self, ids: &[String]) -> Result<(), LibraryError> {
        if ids.len() != self.0.len() {
            return Err(LibraryError::InvalidOrder);
        }
        let expected: BTreeSet<_> = self.0.iter().map(|entry| entry.id.as_str()).collect();
        let received: BTreeSet<_> = ids.iter().map(String::as_str).collect();
        if expected != received || received.len() != ids.len() {
            return Err(LibraryError::InvalidOrder);
        }
        let mut by_id = self
            .0
            .drain(..)
            .map(|entry| (entry.id.clone(), entry))
            .collect::<std::collections::BTreeMap<_, _>>();
        self.0 = ids
            .iter()
            .map(|id| by_id.remove(id).expect("validated bookmark order"))
            .collect();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deserialized_bookmarks_are_validated_and_normalized() {
        let mut store: BookmarkStore = serde_json::from_value(serde_json::json!([
            {
                "id": "bookmark_one",
                "title": "  Example\n",
                "url": "https://example.com/",
                "folder": "  Work  "
            }
        ]))
        .unwrap();
        store.validate_and_normalize().unwrap();
        assert_eq!(store.as_slice()[0].title, "Example");
        assert_eq!(store.as_slice()[0].folder.as_deref(), Some("Work"));

        let mut unsafe_store: BookmarkStore = serde_json::from_value(serde_json::json!([
            {
                "id": "bookmark_bad",
                "title": "Unsafe",
                "url": "javascript:alert(1)",
                "folder": null
            }
        ]))
        .unwrap();
        assert_eq!(
            unsafe_store.validate_and_normalize(),
            Err(LibraryError::InvalidUrl)
        );
    }

    #[test]
    fn by_url_returns_the_matching_bookmark_without_mutating_order() {
        let mut store = BookmarkStore::default();
        for (id, url) in [
            ("bookmark_one", "https://example.com/"),
            ("bookmark_two", "https://example.org/"),
        ] {
            store.add(Bookmark {
                id: id.into(),
                title: id.into(),
                url: url.into(),
                folder: None,
            }).unwrap();
        }
        assert_eq!(store.by_url("https://example.org/").unwrap().id, "bookmark_two");
        assert!(store.by_url("https://missing.example/").is_none());
        assert_eq!(store.as_slice()[0].id, "bookmark_one");
    }

    #[test]
    fn update_preserves_order_and_rejects_invalid_changes() {
        let mut store = BookmarkStore::default();
        let original = Bookmark {
            id: "one".into(), title: "Original".into(),
            url: "https://example.com/".into(), folder: None,
        };
        store.add(original.clone()).unwrap();
        let mut edited = original.clone();
        edited.url = "javascript:alert(1)".into();
        assert_eq!(store.update(edited), Err(LibraryError::InvalidUrl));
        assert_eq!(store.as_slice()[0], original);
        let mut edited = original.clone();
        edited.title = "  Updated  ".into();
        edited.folder = Some("  Work  ".into());
        store.update(edited).unwrap();
        assert_eq!(store.as_slice()[0].title, "Updated");
        assert_eq!(store.as_slice()[0].folder.as_deref(), Some("Work"));
        let mut missing = original;
        missing.id = "missing".into();
        assert_eq!(store.update(missing), Err(LibraryError::NotFound));
    }

    #[test]
    fn bookmarks_reject_unsafe_urls_and_reorder_without_loss() {
        let mut store = BookmarkStore::default();
        assert_eq!(
            store.add(Bookmark {
                id: "one".into(),
                title: "One".into(),
                url: "javascript:alert(1)".into(),
                folder: None
            }),
            Err(LibraryError::InvalidUrl)
        );
        store
            .add(Bookmark {
                id: "one".into(),
                title: "One".into(),
                url: "https://example.com".into(),
                folder: None,
            })
            .unwrap();
        store
            .add(Bookmark {
                id: "two".into(),
                title: "Two".into(),
                url: "https://example.org".into(),
                folder: None,
            })
            .unwrap();
        store.reorder(&["two".into(), "one".into()]).unwrap();
        assert_eq!(store.as_slice()[0].id, "two");
        assert_eq!(
            store.reorder(&["two".into(), "two".into()]),
            Err(LibraryError::InvalidOrder)
        );
    }
}
