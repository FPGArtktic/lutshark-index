// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Findings: review threads classified with criteria components (for
//! example `ADV_ARC.1`) and a verdict.
//!
//! * A thread card shows the verdict and components in its header and the
//!   finding with its history in its body.
//! * `/review/{thread}/finding` is the form that classifies a thread:
//!   verdict radio buttons and one checkbox per component of every loaded
//!   catalogue. Saving no verdict and no component makes the thread a
//!   plain thread again; every classification stays in the history.
//! * `/criteria` and `/api/v1/criteria` show the loaded catalogues.
//!
//! Classifying needs [`Permission::Comment`], like every other change of a
//! thread, and the same-origin check of the comment routes.

use std::fmt::Write as _;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Uri};
use axum::response::{Html, IntoResponse, Json, Response};
use lutshark_auth::Permission;
use lutshark_store::review::{Action, ComponentRef, Finding, Thread, ThreadId, Verdict};
use serde::Deserialize;

use super::comments::{
    Ctx, Refused, act, back_to, datetime, refused, thread_card, thread_url, who,
};
use super::{api_denied, chrome, page_denied, url_encode};
use crate::criteria::{Catalogue, Origin};
use crate::html::{Nav, escape, page};
use crate::{AppState, access};

/// Link to the classification form of `thread`, returning to `back`.
pub(super) fn finding_url(thread: ThreadId, back: &str) -> String {
    format!("/review/{thread}/finding?back={}", url_encode(back))
}

pub(super) fn verdict_class(v: Verdict) -> &'static str {
    match v {
        Verdict::Pass => "pass",
        Verdict::Fail => "fail",
        Verdict::Inconclusive => "inconclusive",
        Verdict::NotApplicable => "na",
    }
}

fn verdict_badge(v: Option<Verdict>) -> String {
    match v {
        Some(v) => format!(
            "<span class=\"badge verdict v-{}\">{}</span>",
            verdict_class(v),
            v.as_str()
        ),
        None => "<span class=\"badge verdict\">no verdict</span>".to_owned(),
    }
}

fn component_title(c: &ComponentRef) -> String {
    format!("{}: {} ({})", c.id, c.title, c.catalogue)
}

/// Header badges of a finding: verdict and up to four component ids.
pub(super) fn badges(f: &Finding) -> String {
    let mut s = verdict_badge(f.verdict);
    for c in f.components.iter().take(4) {
        let _ = write!(
            s,
            "<span class=\"ccid\" title=\"{}\">{}</span>",
            escape(&component_title(c)),
            escape(&c.id)
        );
    }
    if f.components.len() > 4 {
        let _ = write!(
            s,
            "<span class=\"ccid more\">+{}</span>",
            f.components.len() - 4
        );
    }
    s
}

/// Every classification of `t`, oldest first.
fn classifications(
    t: &Thread,
) -> Vec<(
    &lutshark_store::review::Event,
    Option<Verdict>,
    &[ComponentRef],
    &str,
)> {
    t.events
        .iter()
        .filter_map(|e| match &e.action {
            Action::Classify {
                verdict,
                components,
                rationale,
            } => Some((e, *verdict, components.as_slice(), rationale.as_str())),
            _ => None,
        })
        .collect()
}

fn history(t: &Thread) -> String {
    let all = classifications(t);
    if all.len() < 2 {
        return String::new();
    }
    let mut s = format!(
        "<details class=\"hist\"><summary>Finding history ({} changes)</summary><ol>",
        all.len()
    );
    for (e, verdict, components, rationale) in all {
        let ids: Vec<&str> = components.iter().map(|c| c.id.as_str()).collect();
        let _ = write!(
            s,
            "<li><div class=\"cmeta\"><b>{}</b><span>{}</span></div><div class=\"cbody\">{}{}{}</div></li>",
            escape(&who(e.actor.as_deref())),
            datetime(e.at),
            if components.is_empty() && verdict.is_none() {
                "cleared: no longer a finding".to_owned()
            } else {
                verdict.map_or("no verdict", Verdict::as_str).to_owned()
            },
            if ids.is_empty() {
                String::new()
            } else {
                format!(" \u{b7} {}", escape(&ids.join(", ")))
            },
            if rationale.is_empty() {
                String::new()
            } else {
                format!("<br><span class=\"muted\">{}</span>", escape(rationale))
            }
        );
    }
    s.push_str("</ol></details>");
    s
}

/// The finding inside a thread card (with its history), if the thread is
/// or was one.
pub(super) fn block(t: &Thread, f: Option<&Finding>) -> String {
    let Some(f) = f else {
        let h = history(t);
        return if h.is_empty() {
            String::new()
        } else {
            format!("<div class=\"finding cleared\">{h}</div>")
        };
    };
    let mut s = format!(
        "<div class=\"finding\"><div class=\"fhead\"><b>Finding</b>{}<span class=\"muted\">classified by {} \u{b7} {}</span></div>",
        verdict_badge(f.verdict),
        escape(&who(f.classified.actor.as_deref())),
        datetime(f.classified.at)
    );
    if !f.components.is_empty() {
        s.push_str("<ul class=\"ccl\">");
        for c in &f.components {
            let _ = write!(
                s,
                "<li><b>{}</b> {} <span class=\"muted\">{} ({})</span></li>",
                escape(&c.id),
                escape(&c.title),
                escape(&c.catalogue),
                escape(&c.version)
            );
        }
        s.push_str("</ul>");
    }
    if !f.rationale.is_empty() {
        let _ = write!(
            s,
            "<div class=\"rationale\"><b>Rationale</b><div class=\"cbody\">{}</div></div>",
            escape(&f.rationale)
        );
    }
    s.push_str(&history(t));
    s.push_str("</div>");
    s
}

/// The verdict counts and the components used by the findings of a
/// project, as filter links (`component` is the active filter).
pub(super) fn summary(threads: &[Thread], component: Option<&str>) -> String {
    let findings: Vec<Finding> = threads.iter().filter_map(Thread::finding).collect();
    let mut s = String::from("<div class=\"reviewbar findings\"><span>");
    for v in Verdict::ALL {
        let n = findings.iter().filter(|f| f.verdict == Some(v)).count();
        let _ = write!(s, "{} <b>{n}</b> ", verdict_badge(Some(v)));
    }
    let undecided = findings.iter().filter(|f| f.verdict.is_none()).count();
    let _ = write!(
        s,
        "{} <b>{undecided}</b></span><span class=\"chips\">",
        verdict_badge(None)
    );
    let mut used: std::collections::BTreeMap<&str, (usize, &ComponentRef)> =
        std::collections::BTreeMap::new();
    for f in &findings {
        for c in &f.components {
            used.entry(c.id.as_str()).or_insert((0, c)).0 += 1;
        }
    }
    for (id, (n, c)) in &used {
        let _ = write!(
            s,
            "<a class=\"{}\" href=\"?state=findings&amp;component={}\" title=\"{}\">{} \u{d7}{n}</a>",
            if component == Some(*id) { "on" } else { "open" },
            escape(&url_encode(id)),
            escape(&component_title(c)),
            escape(id)
        );
    }
    s.push_str("</span>");
    if let Some(c) = component {
        let _ = write!(
            s,
            "<span>Only <b>{}</b>. <a href=\"?state=findings\">Show all findings</a></span>",
            escape(c)
        );
    }
    s.push_str("<a class=\"all\" href=\"/criteria\">Catalogues</a></div>");
    s
}

// ----- the classification form ---------------------------------------------

#[derive(Deserialize, Default)]
pub(super) struct BackParam {
    #[serde(default)]
    back: String,
}

fn catalogue_section(c: &Catalogue, current: &[ComponentRef], first: bool) -> String {
    let selected = current.iter().filter(|r| c.contains(r)).count();
    let mut s = format!(
        "<details class=\"cat\"{}><summary><b>{}</b><span class=\"muted\">{} \u{b7} {} components{}</span></summary>",
        if first || selected > 0 { " open" } else { "" },
        escape(&c.name),
        escape(&c.version),
        c.len(),
        if selected > 0 {
            format!(" \u{b7} {selected} selected")
        } else {
            String::new()
        }
    );
    if c.note.is_some() {
        s.push_str(
            "<p class=\"muted\">This catalogue file carries a maintenance note; see \
             <a href=\"/criteria\">CC catalogues</a>.</p>",
        );
    }
    // The classes that apply to source code first; the others folded
    // unless something in them is selected.
    let source = |id: &str| ["ADV", "ATE", "AVA"].iter().any(|p| id.starts_with(p));
    let (first, rest): (Vec<_>, Vec<_>) = c.families.iter().partition(|f| source(&f.id));
    let rest_selected = rest.iter().any(|f| {
        f.components.iter().any(|comp| {
            current
                .iter()
                .any(|r| r.catalogue == c.name && r.version == c.version && r.id == comp.id)
        })
    });
    let mut classes: Vec<&str> = rest
        .iter()
        .map(|f| f.id.split('_').next().unwrap_or(&f.id))
        .collect();
    classes.dedup();
    let others_open = format!(
        "<details class=\"others\"{}><summary>Other assurance classes ({})</summary>",
        if rest_selected { " open" } else { "" },
        escape(&classes.join(", "))
    );
    for (i, fam) in first.iter().chain(rest.iter()).enumerate() {
        if i == first.len() && !rest.is_empty() {
            s.push_str(&others_open);
        }
        let _ = write!(
            s,
            "<fieldset class=\"fam\"><legend><b>{}</b> {}</legend>",
            escape(&fam.id),
            escape(&fam.title)
        );
        if !fam.description.is_empty() {
            let _ = write!(s, "<p class=\"muted\">{}</p>", escape(&fam.description));
        }
        for comp in &fam.components {
            let checked = current
                .iter()
                .any(|r| r.catalogue == c.name && r.version == c.version && r.id == comp.id);
            let _ = write!(
                s,
                "<label class=\"cc\" title=\"{}\"><input type=\"checkbox\" name=\"c\" value=\"{}|{}\"{}> <b>{}</b> {}</label>",
                escape(&comp.description),
                escape(&c.key),
                escape(&comp.id),
                if checked { " checked" } else { "" },
                escape(&comp.id),
                escape(&comp.title)
            );
        }
        s.push_str("</fieldset>");
    }
    if !rest.is_empty() {
        s.push_str("</details>");
    }
    s.push_str("</details>");
    s
}

fn finding_form(state: &AppState, t: &Thread, back: &str) -> String {
    let finding = t.finding();
    let current: &[ComponentRef] = finding.as_ref().map_or(&[], |f| f.components.as_slice());
    let verdict = finding.as_ref().and_then(|f| f.verdict);
    let mut radios = format!(
        "<label><input type=\"radio\" name=\"verdict\" value=\"\"{}> not decided</label>",
        if verdict.is_none() { " checked" } else { "" }
    );
    for v in Verdict::ALL {
        let _ = write!(
            radios,
            "<label class=\"v-{}\"><input type=\"radio\" name=\"verdict\" value=\"{}\"{}> {}</label>",
            verdict_class(v),
            v.as_str(),
            if verdict == Some(v) { " checked" } else { "" },
            v.as_str()
        );
    }
    let mut cats = String::new();
    for (i, c) in state.criteria.all().iter().enumerate() {
        cats.push_str(&catalogue_section(c, current, i == 0));
    }
    // Components recorded from catalogues that are no longer loaded stay
    // selectable, so saving the form does not drop them silently.
    let orphans: Vec<(usize, &ComponentRef)> = current
        .iter()
        .enumerate()
        .filter(|(_, r)| state.criteria.of(r).is_none())
        .collect();
    if !orphans.is_empty() {
        cats.push_str(
            "<fieldset class=\"fam\"><legend><b>Recorded</b> components of catalogues that are not loaded</legend>",
        );
        for (i, r) in orphans {
            let _ = write!(
                cats,
                "<label class=\"cc\"><input type=\"checkbox\" name=\"c\" value=\"kept|{i}\" checked> <b>{}</b> {} <span class=\"muted\">{} ({})</span></label>",
                escape(&r.id),
                escape(&r.title),
                escape(&r.catalogue),
                escape(&r.version)
            );
        }
        cats.push_str("</fieldset>");
    }
    format!(
        "<form class=\"card pad findingform\" method=\"post\" action=\"/review/{id}/finding\">\
         <input type=\"hidden\" name=\"back\" value=\"{back}\">\
         <fieldset class=\"verdicts\"><legend>Verdict</legend>{radios}</fieldset>\
         <label class=\"field\">Rationale <span class=\"muted\">(why this verdict and these \
         components; recorded with the finding)</span>\
         <textarea name=\"rationale\" rows=\"4\" maxlength=\"{max}\">{rationale}</textarea></label>\
         <div class=\"actions\"><button class=\"btn\" type=\"submit\">Save finding</button></div>\
         <h2>Components</h2><p class=\"muted\">The components this thread is evidence for. \
         The catalogue name, version and title are recorded with the finding.</p>{cats}\
         <div class=\"actions\"><button class=\"btn\" type=\"submit\">Save finding</button>\
         <a class=\"btn ghost\" href=\"{cancel}\">Cancel</a>\
         <span class=\"muted\">No verdict and no component make it a plain thread again; the history is kept.</span></div></form>",
        id = t.id,
        back = escape(back),
        cancel = escape(&format!("{back}#T{}", t.id)),
        max = lutshark_store::review::MAX_BODY_BYTES,
        rationale = escape(finding.as_ref().map_or("", |f| f.rationale.as_str())),
    )
}

/// `GET /review/{thread}/finding`: the classification form.
pub(super) async fn finding_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(thread): Path<i64>,
    Query(q): Query<BackParam>,
) -> Response {
    let principal = match access(&state, &headers, Some(Permission::Comment)) {
        Ok(p) => p,
        Err(d) => return page_denied(&state, &headers, &d),
    };
    let (store, id) = (state.review.clone(), ThreadId(thread));
    let t = match tokio::task::spawn_blocking(move || store.thread(id)).await {
        Ok(Ok(Some(t))) => t,
        Ok(Ok(None)) => {
            return refused(
                &state,
                &headers,
                Refused::NotFound(format!("There is no thread {thread}.")),
            );
        }
        Ok(Err(e)) => return refused(&state, &headers, e.into()),
        Err(_) => return refused(&state, &headers, Refused::Internal),
    };
    let fallback = thread_url(&t);
    let fallback = fallback.split('#').next().unwrap_or_default().to_owned();
    let back = back_to(&q.back, fallback);
    let ctx = Ctx {
        user: principal.user.as_deref(),
        can_write: false,
        back: &back,
        excerpt: true,
    };
    let a = &t.anchor;
    let body = format!(
        "<div class=\"toolbar\"><h1 class=\"crumbs\"><a href=\"{}\">{}</a> / Common Criteria finding</h1></div>{}\
         <p class=\"muted\">{} at {} \u{b7} <a href=\"{}\">open the thread</a> \u{b7} <a href=\"/criteria\">catalogues</a></p>\
         <div class=\"comments\">{}</div>{}",
        escape(&super::comments::list_url(&a.project)),
        escape(&a.project),
        super::comments::no_login_notice(principal.user.as_deref()),
        escape(a.path.as_str()),
        escape(a.commit.short()),
        escape(&thread_url(&t)),
        thread_card(&t, &ctx, ""),
        finding_form(&state, &t, &back)
    );
    let mut c = chrome(&state, &headers, Nav::Projects, "/projects");
    c.principal = Some(&principal);
    Html(page("Common Criteria finding", &c, &body)).into_response()
}

/// Decodes one `application/x-www-form-urlencoded` component.
fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let hex = |j: usize| {
            bytes
                .get(j)
                .and_then(|h| char::from(*h).to_digit(16))
                .and_then(|d| u8::try_from(d).ok())
        };
        match b {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' => {
                if let (Some(hi), Some(lo)) = (hex(i + 1), hex(i + 2)) {
                    out.push(hi << 4 | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            _ => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The fields of a form body, repeated names kept (the `Form` extractor
/// cannot read the repeated checkbox `c`).
pub(super) fn form_fields(body: &str) -> Vec<(String, String)> {
    body.split('&')
        .filter(|kv| !kv.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (decode(k), decode(v))
        })
        .collect()
}

/// The classification a form asks for, against the current finding of `t`.
fn classification(
    state: &AppState,
    t: &Thread,
    fields: &[(String, String)],
) -> Result<Action, Refused> {
    let current = t.finding().map(|f| f.components).unwrap_or_default();
    let mut verdict = None;
    let mut components = Vec::new();
    let mut rationale = String::new();
    for (k, v) in fields {
        match k.as_str() {
            "rationale" => v.replace("\r\n", "\n").trim().clone_into(&mut rationale),
            "verdict" if !v.is_empty() => {
                verdict = Some(
                    Verdict::parse(v)
                        .ok_or_else(|| Refused::Invalid(format!("unknown verdict {v:?}")))?,
                );
            }
            "c" => {
                let (key, id) = v
                    .split_once('|')
                    .ok_or_else(|| Refused::Invalid(format!("malformed component {v:?}")))?;
                let r = if key == "kept" {
                    id.parse::<usize>()
                        .ok()
                        .and_then(|i| current.get(i))
                        .cloned()
                        .ok_or_else(|| Refused::Invalid("the finding changed meanwhile".into()))?
                } else {
                    let cat = state
                        .criteria
                        .get(key)
                        .ok_or_else(|| Refused::Invalid(format!("no catalogue {key:?}")))?;
                    let (_, comp) = cat.component(id).ok_or_else(|| {
                        Refused::Invalid(format!("{} has no component {id}", cat.name))
                    })?;
                    cat.reference(comp)
                };
                if !components.contains(&r) {
                    components.push(r);
                }
            }
            _ => {}
        }
    }
    Ok(Action::Classify {
        verdict,
        components,
        rationale,
    })
}

/// `POST /review/{thread}/finding`: saves a classification.
pub(super) async fn save_finding(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    Path(thread): Path<i64>,
    body: String,
) -> Response {
    let fields = form_fields(&body);
    let back = fields
        .iter()
        .find(|(k, _)| k == "back")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    // Permission and origin are checked before anything is read.
    if let Err(r) = super::comments::writer(&state, &headers, &uri) {
        return refused(&state, &headers, r);
    }
    let (store, id) = (state.review.clone(), ThreadId(thread));
    let t = match tokio::task::spawn_blocking(move || store.thread(id)).await {
        Ok(Ok(Some(t))) => t,
        Ok(Ok(None)) => {
            return refused(
                &state,
                &headers,
                Refused::NotFound(format!("There is no thread {thread}.")),
            );
        }
        Ok(Err(e)) => return refused(&state, &headers, e.into()),
        Err(_) => return refused(&state, &headers, Refused::Internal),
    };
    match classification(&state, &t, &fields) {
        Ok(action) => act(&state, &headers, &uri, t.id, None, action, &back).await,
        Err(r) => refused(&state, &headers, r),
    }
}

// ----- catalogues ------------------------------------------------------------

/// `GET /criteria`: the loaded catalogues.
pub(super) async fn criteria_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let principal = match access(&state, &headers, Some(Permission::ViewComments)) {
        Ok(p) => p,
        Err(d) => return page_denied(&state, &headers, &d),
    };
    let mut body = String::from(
        "<div class=\"toolbar\"><h1>Criteria catalogues</h1></div>\
         <p class=\"muted\">Findings are tagged with components of these catalogues. \
         Administrators add catalogues as files in <code>[review] catalogue_dir</code>.</p>",
    );
    for c in state.criteria.all() {
        let origin = match &c.origin {
            Origin::BuiltIn => "built in".to_owned(),
            Origin::File(p) => format!(
                "file {}",
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
        };
        let _ = write!(
            body,
            "<details class=\"card pad cat\" id=\"{key}\"><summary><b>{name}</b><span class=\"muted\">{version} \u{b7} {n} components \u{b7} {origin} \u{b7} key {key}</span></summary>\
             <p class=\"muted\">{source}</p>{note}<table class=\"grid\"><thead><tr><th>Component</th><th>Title</th><th>Family</th></tr></thead><tbody>",
            key = escape(&c.key),
            name = escape(&c.name),
            version = escape(&c.version),
            n = c.len(),
            source = escape(&c.source),
            note = c
                .note
                .as_ref()
                .map(|n| format!("<p class=\"alert\">{}</p>", escape(n)))
                .unwrap_or_default(),
        );
        for f in &c.families {
            for comp in &f.components {
                let _ = write!(
                    body,
                    "<tr><td><b>{}</b></td><td>{}</td><td title=\"{}\">{} {}</td></tr>",
                    escape(&comp.id),
                    escape(&comp.title),
                    escape(&f.description),
                    escape(&f.id),
                    escape(&f.title)
                );
            }
        }
        body.push_str("</tbody></table></details>");
    }
    let mut ch = chrome(&state, &headers, Nav::Criteria, "/criteria");
    ch.principal = Some(&principal);
    Html(page("Criteria catalogues", &ch, &body)).into_response()
}

/// `GET /api/v1/criteria`: the loaded catalogues as JSON.
pub(super) async fn api_criteria(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(d) = access(&state, &headers, Some(Permission::ViewComments)) {
        return api_denied(&d);
    }
    Json(serde_json::json!({ "catalogues": state.criteria.all() })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_bodies_keep_repeated_fields() {
        let f = form_fields(
            "verdict=n%2Fa&c=cc-3.1r5%7CADV_ARC.1&c=cc-2022%7CALC_TDA.1&back=%2Fp%2Fx+y",
        );
        assert_eq!(f[0], ("verdict".into(), "n/a".into()));
        assert_eq!(f[1].1, "cc-3.1r5|ADV_ARC.1");
        assert_eq!(f[2].1, "cc-2022|ALC_TDA.1");
        assert_eq!(f[3].1, "/p/x y");
        assert_eq!(decode("%zz%4"), "%zz%4");
        assert_eq!(decode("%C5%82"), "\u{142}");
    }
}
