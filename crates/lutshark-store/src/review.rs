// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Review comments of an evaluation team.
//!
//! A [`Thread`] is anchored to a line range of one file at one commit
//! ([`Anchor`]), together with the text of those lines at that commit, so
//! that later versions can tell whether the comment still applies.
//! Everything done to a thread is an [`Event`] in an append-only log:
//! comments, edits, deletions, resolving and reopening. The current state
//! (what a reader sees) is derived from the log ([`Thread::comments`],
//! [`Thread::resolution`]); nothing is ever changed or removed, so the log
//! is the audit trail.
//!
//! # Invariants
//!
//! * Every event records when it happened and who did it (`None` is the
//!   anonymous principal of auth mode `none`).
//! * [`check_anchor`] and [`check_action`] are the only rules on content;
//!   both stores apply them before writing. Who may do what (for example
//!   that only the author edits a comment) is decided by the caller.
//! * Review data refers to commits by id and is independent of the index:
//!   forgetting or re-indexing a commit never touches it.

use std::fmt;

use lutshark_model::{CommitId, RepoPath};
use serde::{Deserialize, Serialize};

use crate::StoreError;

/// Longest comment, in bytes.
pub const MAX_BODY_BYTES: usize = 16 * 1024;

/// Most lines one thread may cover.
pub const MAX_ANCHOR_LINES: u32 = 1000;

/// Longest excerpt (the anchored lines), in bytes.
pub const MAX_EXCERPT_BYTES: usize = 256 * 1024;

/// Identifier of a thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ThreadId(pub i64);

/// Identifier of an event. A comment is identified by the id of the event
/// that posted it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EventId(pub i64);

impl fmt::Display for ThreadId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Display for EventId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Where a thread is attached: lines `start..=end` of `path` at `commit`
/// of `project`, and the text of those lines there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    /// Project name.
    pub project: String,
    /// Commit the comment was written on.
    pub commit: CommitId,
    /// File.
    pub path: RepoPath,
    /// First line (1-based).
    pub start: u32,
    /// Last line, inclusive.
    pub end: u32,
    /// Lines `start..=end` at `commit`, joined with `\n`.
    pub excerpt: String,
}

/// Something done to a thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    /// A new comment (the first one opens the thread, later ones reply).
    Comment {
        /// Text, shown as plain text.
        body: String,
    },
    /// A new text for a comment; earlier texts stay in the history.
    Edit {
        /// The comment.
        comment: EventId,
        /// The new text.
        body: String,
    },
    /// The comment is withdrawn; its texts stay in the history.
    Delete {
        /// The comment.
        comment: EventId,
    },
    /// The thread is marked done.
    Resolve,
    /// A resolved thread is open again.
    Reopen,
}

impl Action {
    /// Stable lowercase name, as stored.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Comment { .. } => "comment",
            Self::Edit { .. } => "edit",
            Self::Delete { .. } => "delete",
            Self::Resolve => "resolve",
            Self::Reopen => "reopen",
        }
    }
}

/// One entry of a thread's log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// Identifier, increasing in the order events were stored.
    pub id: EventId,
    /// Unix time in seconds (UTC).
    pub at: i64,
    /// User name; `None` for the anonymous principal (auth mode `none`).
    pub actor: Option<String>,
    /// What was done.
    #[serde(flatten)]
    pub action: Action,
}

/// A thread and its complete log, oldest event first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thread {
    /// Identifier.
    pub id: ThreadId,
    /// Where it is attached.
    pub anchor: Anchor,
    /// The log; the first event is the comment that opened the thread.
    pub events: Vec<Event>,
}

/// One version of a comment's text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Revision {
    /// When it was written.
    pub at: i64,
    /// Who wrote it.
    pub actor: Option<String>,
    /// The text.
    pub body: String,
}

/// When and by whom something was done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Stamp {
    /// Unix time in seconds (UTC).
    pub at: i64,
    /// User name; `None` for the anonymous principal.
    pub actor: Option<String>,
}

/// The current state of one comment, derived from the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Comment {
    /// Identifier (the event that posted it).
    pub id: EventId,
    /// Author.
    pub author: Option<String>,
    /// When it was posted.
    pub posted_at: i64,
    /// Every text it had, oldest first; the last one is current.
    pub revisions: Vec<Revision>,
    /// Set once the comment was deleted.
    pub deleted: Option<Stamp>,
}

impl Comment {
    /// The current text.
    #[must_use]
    pub fn body(&self) -> &str {
        self.revisions.last().map_or("", |r| r.body.as_str())
    }

    /// Whether the text was changed after posting.
    #[must_use]
    pub fn edited(&self) -> bool {
        self.revisions.len() > 1
    }
}

impl Thread {
    /// The comments in posting order, with their history.
    #[must_use]
    pub fn comments(&self) -> Vec<Comment> {
        let mut out: Vec<Comment> = Vec::new();
        for e in &self.events {
            match &e.action {
                Action::Comment { body } => out.push(Comment {
                    id: e.id,
                    author: e.actor.clone(),
                    posted_at: e.at,
                    revisions: vec![Revision {
                        at: e.at,
                        actor: e.actor.clone(),
                        body: body.clone(),
                    }],
                    deleted: None,
                }),
                Action::Edit { comment, body } => {
                    if let Some(c) = out.iter_mut().find(|c| c.id == *comment) {
                        c.revisions.push(Revision {
                            at: e.at,
                            actor: e.actor.clone(),
                            body: body.clone(),
                        });
                    }
                }
                Action::Delete { comment } => {
                    if let Some(c) = out.iter_mut().find(|c| c.id == *comment) {
                        c.deleted = Some(Stamp {
                            at: e.at,
                            actor: e.actor.clone(),
                        });
                    }
                }
                Action::Resolve | Action::Reopen => {}
            }
        }
        out
    }

    /// When and by whom the thread was resolved, if it is resolved now.
    #[must_use]
    pub fn resolution(&self) -> Option<Stamp> {
        let mut state = None;
        for e in &self.events {
            match e.action {
                Action::Resolve => {
                    state = Some(Stamp {
                        at: e.at,
                        actor: e.actor.clone(),
                    });
                }
                Action::Reopen => state = None,
                _ => {}
            }
        }
        state
    }

    /// When the thread was opened and by whom.
    #[must_use]
    pub fn opened(&self) -> Option<Stamp> {
        self.events.first().map(|e| Stamp {
            at: e.at,
            actor: e.actor.clone(),
        })
    }

    /// When anything last happened to the thread.
    #[must_use]
    pub fn last_activity(&self) -> i64 {
        self.events.last().map_or(0, |e| e.at)
    }
}

fn rejected(why: impl Into<String>) -> StoreError {
    StoreError::Rejected(why.into())
}

fn check_body(body: &str) -> Result<(), StoreError> {
    if body.trim().is_empty() {
        return Err(rejected("the comment is empty"));
    }
    if body.len() > MAX_BODY_BYTES {
        return Err(rejected(format!(
            "the comment is longer than {MAX_BODY_BYTES} bytes"
        )));
    }
    Ok(())
}

/// Checks an anchor before a thread is opened.
///
/// # Errors
///
/// [`StoreError::Rejected`] if the project name is empty, the line range
/// is empty, reversed or longer than [`MAX_ANCHOR_LINES`], or the excerpt
/// is longer than [`MAX_EXCERPT_BYTES`].
pub fn check_anchor(anchor: &Anchor) -> Result<(), StoreError> {
    if anchor.project.is_empty() {
        return Err(rejected("no project"));
    }
    if anchor.start == 0 || anchor.end < anchor.start {
        return Err(rejected(format!(
            "invalid line range {}-{}",
            anchor.start, anchor.end
        )));
    }
    if anchor.end - anchor.start >= MAX_ANCHOR_LINES {
        return Err(rejected(format!(
            "a comment covers at most {MAX_ANCHOR_LINES} lines"
        )));
    }
    if anchor.excerpt.len() > MAX_EXCERPT_BYTES {
        return Err(rejected("the commented lines are too long"));
    }
    Ok(())
}

/// Checks `action` against the current state of `thread`.
///
/// # Errors
///
/// [`StoreError::Rejected`] if a comment text is empty or too long, an
/// edit or deletion names no live comment of this thread, an edit does
/// not change the text, or the thread is already in the state that
/// resolving or reopening would set.
pub fn check_action(thread: &Thread, action: &Action) -> Result<(), StoreError> {
    let live = |id: EventId| {
        thread
            .comments()
            .into_iter()
            .find(|c| c.id == id && c.deleted.is_none())
            .ok_or_else(|| rejected(format!("thread {} has no comment {id}", thread.id)))
    };
    match action {
        Action::Comment { body } => check_body(body),
        Action::Edit { comment, body } => {
            check_body(body)?;
            if live(*comment)?.body() == body {
                return Err(rejected("the text is unchanged"));
            }
            Ok(())
        }
        Action::Delete { comment } => live(*comment).map(|_| ()),
        Action::Resolve if thread.resolution().is_some() => {
            Err(rejected("the thread is already resolved"))
        }
        Action::Reopen if thread.resolution().is_none() => {
            Err(rejected("the thread is not resolved"))
        }
        Action::Resolve | Action::Reopen => Ok(()),
    }
}

/// Storage of review threads.
pub trait ReviewStore: Send + Sync {
    /// Opens a thread at `anchor` with its first comment.
    ///
    /// # Errors
    ///
    /// [`StoreError::Rejected`] if [`check_anchor`] or [`check_action`]
    /// refuses the anchor or the comment; storage errors.
    fn open_thread(
        &self,
        anchor: &Anchor,
        body: &str,
        actor: Option<&str>,
        at: i64,
    ) -> Result<ThreadId, StoreError>;

    /// Appends `action` to the log of `thread`.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchThread`] if the thread does not exist;
    /// [`StoreError::Rejected`] if [`check_action`] refuses the action;
    /// storage errors.
    fn append(
        &self,
        thread: ThreadId,
        action: &Action,
        actor: Option<&str>,
        at: i64,
    ) -> Result<EventId, StoreError>;

    /// The thread with `id`, if any.
    ///
    /// # Errors
    ///
    /// Storage errors.
    fn thread(&self, id: ThreadId) -> Result<Option<Thread>, StoreError>;

    /// Threads of `project`, of one file if `path` is given, oldest first.
    ///
    /// # Errors
    ///
    /// Storage errors.
    fn threads(&self, project: &str, path: Option<&RepoPath>) -> Result<Vec<Thread>, StoreError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: i64, actor: &str, action: Action) -> Event {
        Event {
            id: EventId(id),
            at: id * 10,
            actor: Some(actor.into()),
            action,
        }
    }

    fn thread(events: Vec<Event>) -> Thread {
        Thread {
            id: ThreadId(1),
            anchor: Anchor {
                project: "p".into(),
                commit: CommitId::new("a".repeat(40)).unwrap(),
                path: RepoPath::new("top.v").unwrap(),
                start: 3,
                end: 4,
                excerpt: "a\nb".into(),
            },
            events,
        }
    }

    fn comment(body: &str) -> Action {
        Action::Comment { body: body.into() }
    }

    #[test]
    fn the_state_is_derived_from_the_log() {
        let t = thread(vec![
            ev(1, "ann", comment("first")),
            ev(2, "bob", comment("reply")),
            ev(
                3,
                "ann",
                Action::Edit {
                    comment: EventId(1),
                    body: "first, fixed".into(),
                },
            ),
            ev(
                4,
                "bob",
                Action::Delete {
                    comment: EventId(2),
                },
            ),
            ev(5, "ann", Action::Resolve),
        ]);
        let c = t.comments();
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].body(), "first, fixed");
        assert!(c[0].edited());
        assert_eq!(c[0].revisions[0].body, "first");
        assert_eq!(c[1].deleted.as_ref().map(|d| d.at), Some(40));
        // A deleted comment keeps its text in the history.
        assert_eq!(c[1].body(), "reply");
        assert_eq!(t.resolution().map(|r| r.at), Some(50));
        assert_eq!(t.opened().and_then(|o| o.actor).as_deref(), Some("ann"));
        assert_eq!(t.last_activity(), 50);
    }

    #[test]
    fn reopening_clears_the_resolution() {
        let t = thread(vec![
            ev(1, "ann", comment("x")),
            ev(2, "ann", Action::Resolve),
            ev(3, "bob", Action::Reopen),
        ]);
        assert_eq!(t.resolution(), None);
        assert!(check_action(&t, &Action::Reopen).is_err());
        assert!(check_action(&t, &Action::Resolve).is_ok());
    }

    #[test]
    fn actions_are_checked_against_the_state() {
        let t = thread(vec![
            ev(1, "ann", comment("x")),
            ev(
                2,
                "ann",
                Action::Delete {
                    comment: EventId(1),
                },
            ),
        ]);
        let refused = |a: Action| matches!(check_action(&t, &a), Err(StoreError::Rejected(_)));
        assert!(refused(comment("  \n")));
        assert!(refused(comment(&"x".repeat(MAX_BODY_BYTES + 1))));
        assert!(refused(Action::Edit {
            comment: EventId(1),
            body: "y".into()
        }));
        assert!(refused(Action::Delete {
            comment: EventId(1)
        }));
        assert!(refused(Action::Delete {
            comment: EventId(9)
        }));
        assert!(refused(Action::Reopen));
        assert!(!refused(comment("again")));

        let live = thread(vec![ev(1, "ann", comment("x"))]);
        assert!(
            check_action(
                &live,
                &Action::Edit {
                    comment: EventId(1),
                    body: "x".into()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn anchors_are_checked() {
        let mut a = thread(vec![]).anchor;
        assert!(check_anchor(&a).is_ok());
        a.start = 0;
        assert!(check_anchor(&a).is_err());
        a.start = 5;
        a.end = 4;
        assert!(check_anchor(&a).is_err());
        a.start = 1;
        a.end = MAX_ANCHOR_LINES + 1;
        assert!(check_anchor(&a).is_err());
        a.end = MAX_ANCHOR_LINES;
        assert!(check_anchor(&a).is_ok());
    }

    #[test]
    fn events_serialise_flat() {
        let e = ev(
            7,
            "ann",
            Action::Edit {
                comment: EventId(1),
                body: "b".into(),
            },
        );
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["action"], "edit");
        assert_eq!(v["comment"], 1);
        assert_eq!(v["id"], 7);
    }
}
