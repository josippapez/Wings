//! The fake responses a `mock` command sets for a page's requests: the list as it is checked, the `Fetch` domain's patterns
//! that pause the requests it names, and how each paused request is answered.
//!
//! Only data is faked: what the page's scripts ask for with `fetch`, `XMLHttpRequest` or `EventSource` (Chromium's `XHR`).
//! A script, a style sheet, a page or anything else the page loads always comes from its site: a fake one would be an
//! agent's code in the page's own world, which an agent's script may not reach on a page with a password field, and a
//! fake page would show a site's name over what an agent wrote. The list holds for the site it was set on (`Mocks::site`)
//! until it is set again or the view closes; the page's own requests only, as a frame of another site runs in a process
//! of its own that this never pauses.

use base64::Engine;
use serde_json::{Map, Value, json};

/// The most characters of a mock's `url` pattern, and of its `contentType`.
const URL_MAX: usize = 500;
const TYPE_MAX: usize = 100;
/// The most bytes of a mock's `body`.
const BODY_MAX: usize = 1024 * 1024;

/// What an error says a mock may have.
const KEYS: &str = "url, status, body, contentType and fail";

/// The reason phrase of a mock's status that Chromium has none of its own for (a 599), without which it takes no response.
pub const PHRASE: &str = "Mocked";

/// The fake responses in force, and the origin of the page they were set on (`https://host:port`), the only one they
/// answer on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mocks {
    pub site: Option<String>,
    pub list: Vec<Mock>,
}

/// The type Chromium gives a request of the page's scripts for data (`fetch`, `XMLHttpRequest`, `EventSource`), as a
/// pattern takes it and a paused request says it. Its `Fetch` type is a prefetch, of anything, a script too. A CORS
/// preflight has the type of the request it is for.
const DATA: &str = "XHR";

/// One fake response, and how many requests it answered since it was set.
#[derive(Clone, Debug, PartialEq)]
pub struct Mock {
    /// Which requests it answers, as `Fetch.enable`'s `urlPattern` (`matches`).
    pub url: String,
    pub answer: Answer,
    pub hits: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// A response of `status`, its body as the protocol takes it (base64) and how many bytes it is.
    Fulfill { status: u16, content_type: String, body: String, bytes: usize },
    /// A network error, as a request that found no server has.
    Fail,
}

/// The mocks `list` sets, or an error that names each one it can't take and why.
pub fn parse(list: &[Map<String, Value>]) -> Result<Vec<Mock>, String> {
    let (mut mocks, mut wrong) = (Vec::new(), Vec::new());
    for (at, given) in list.iter().enumerate() {
        match one(given) {
            Ok(mock) => mocks.push(mock),
            Err(why) => wrong.push(format!("mocks[{at}]: {why}")),
        }
    }
    if wrong.is_empty() { Ok(mocks) } else { Err(wrong.join("; ")) }
}

fn one(given: &Map<String, Value>) -> Result<Mock, String> {
    if let Some(key) = given.keys().find(|key| !["url", "status", "body", "contentType", "fail"].contains(&key.as_str())) {
        return Err(format!("there is no {key}, only {KEYS}"));
    }
    let url = given
        .get("url")
        .and_then(Value::as_str)
        .filter(|url| (1..=URL_MAX).contains(&url.chars().count()) && !url.chars().any(char::is_control))
        .ok_or(format!("url has to be a pattern of 1 to {URL_MAX} characters on one line, * for any characters and ? for one at most"))?
        .to_owned();
    let set = |key: &str| given.get(key).is_some_and(|value| !value.is_null());
    match given.get("fail") {
        None | Some(Value::Null | Value::Bool(false)) => {}
        Some(Value::Bool(true)) => {
            return match ["status", "body", "contentType"].into_iter().find(|key| set(key)) {
                Some(key) => Err(format!("a mock that fails has no {key}")),
                None => Ok(Mock { url, answer: Answer::Fail, hits: 0 }),
            };
        }
        Some(_) => return Err("fail has to be true or false".into()),
    }
    let status = match given.get("status") {
        None | Some(Value::Null) => 200,
        Some(status) => status.as_u64().filter(|status| (100..=599).contains(status)).ok_or("status has to be a whole number from 100 to 599")? as u16,
    };
    let body = match given.get("body") {
        None | Some(Value::Null) => "",
        Some(body) => body.as_str().filter(|body| body.len() <= BODY_MAX).ok_or(format!("body has to be a text of at most {} MB", BODY_MAX / 1024 / 1024))?,
    };
    let content_type = match given.get("contentType") {
        None | Some(Value::Null) if serde_json::from_str::<Value>(body).is_ok() => "application/json",
        None | Some(Value::Null) => "text/plain",
        // A header's value: printable ASCII, which Chromium takes.
        Some(kind) => kind
            .as_str()
            .filter(|kind| (1..=TYPE_MAX).contains(&kind.len()) && kind.bytes().all(|byte| (0x20..0x7f).contains(&byte)))
            .ok_or(format!("contentType has to be a type of 1 to {TYPE_MAX} characters, like application/json"))?,
    };
    let answer = Answer::Fulfill { status, content_type: content_type.to_owned(), body: base64::engine::general_purpose::STANDARD.encode(body), bytes: body.len() };
    Ok(Mock { url, answer, hits: 0 })
}

/// What has the page pause the data requests `mocks` answer, at their start, before any of them is sent: no other request
/// even pauses. None pause, and the domain is off, with none.
pub fn enable(mocks: &[Mock]) -> (&'static str, Value) {
    if mocks.is_empty() {
        return ("Fetch.disable", json!({}));
    }
    let patterns: Vec<Value> = mocks.iter().map(|mock| json!({ "urlPattern": mock.url, "resourceType": DATA, "requestStage": "Request" })).collect();
    ("Fetch.enable", json!({ "patterns": patterns }))
}

/// The mocks in force, as a `mock` command answers them: each with the site it answers on, and without its body, which
/// the agent wrote.
pub fn listed(mocks: &Mocks) -> Value {
    Value::Array(
        mocks
            .list
            .iter()
            .map(|mock| match &mock.answer {
                Answer::Fulfill { status, content_type, bytes, .. } => {
                    json!({ "url": mock.url, "site": mocks.site, "status": status, "contentType": content_type, "bytes": bytes, "hits": mock.hits })
                }
                Answer::Fail => json!({ "url": mock.url, "site": mocks.site, "fail": true, "hits": mock.hits }),
            })
            .collect(),
    )
}

/// The answer to the request `Fetch.requestPaused` told of (`paused`): which mock answers it, if one does, and the request
/// that answers it. The first mock whose pattern matches answers a request for data, when a mock may answer on the page
/// now (`may`); a CORS preflight for a mocked address is let through, as the server it never reaches can't. Every other
/// request goes on as it was: a script, a style sheet, a page, a picture, whatever paused it.
pub fn answer(mocks: &[Mock], paused: &Value, may: bool) -> Option<(Option<usize>, &'static str, Value)> {
    let id = paused["requestId"].as_str()?;
    let go_on = Some((None, "Fetch.continueRequest", json!({ "requestId": id })));
    let request = &paused["request"];
    // Only data, though the patterns pause nothing else: a newer Chromium may name a preflight for itself.
    if !may || !(paused["resourceType"] == DATA || paused["resourceType"] == "Preflight") {
        return go_on;
    }
    let Some(at) = request["url"].as_str().and_then(|url| mocks.iter().position(|mock| matches(&mock.url, url))) else { return go_on };
    // The page's own headers, which a page's script can't set (`Origin`, `Access-Control-Request-*`).
    let header = |name: &str| {
        let headers = request["headers"].as_object()?;
        let value = headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name))?.1.as_str()?;
        (value.len() <= 2048 && !value.chars().any(char::is_control)).then_some(value)
    };
    let origin = header("Origin").map(|origin| json!({ "name": "Access-Control-Allow-Origin", "value": origin }));
    let asks = header("Access-Control-Request-Method");
    if paused["resourceType"] == "Preflight" || (request["method"] == "OPTIONS" && asks.is_some()) {
        let mut headers: Vec<Value> = origin.into_iter().collect();
        headers.extend(asks.map(|method| json!({ "name": "Access-Control-Allow-Methods", "value": method })));
        headers.extend(header("Access-Control-Request-Headers").map(|names| json!({ "name": "Access-Control-Allow-Headers", "value": names })));
        return Some((None, "Fetch.fulfillRequest", json!({ "requestId": id, "responseCode": 204, "responseHeaders": headers })));
    }
    match &mocks[at].answer {
        Answer::Fail => Some((Some(at), "Fetch.failRequest", json!({ "requestId": id, "errorReason": "Failed" }))),
        Answer::Fulfill { status, content_type, body, .. } => {
            let mut headers = vec![json!({ "name": "Content-Type", "value": content_type })];
            headers.extend(origin);
            Some((Some(at), "Fetch.fulfillRequest", json!({ "requestId": id, "responseCode": status, "responseHeaders": headers, "body": body })))
        }
    }
}

/// Whether `url` matches `pattern` as Chromium decides which requests `Fetch.enable`'s patterns pause (`base::MatchPattern`,
/// on the address without its `#`): a run of wildcards with a `*` in it takes any number of characters, one of `?`s at most
/// as many as it has, `\` makes the next character plain, and each plain part is taken at the first place it fits. The
/// same rules, so the mock that answers is one whose pattern paused the request.
pub fn matches(pattern: &str, url: &str) -> bool {
    let (pattern, url): (Vec<char>, Vec<char>) = (pattern.chars().collect(), url.chars().collect());
    let (mut p, mut s) = (0, 0);
    loop {
        let mut most = Some(0);
        while let Some(&wild) = pattern.get(p).filter(|c| matches!(c, '*' | '?')) {
            most = if wild == '*' { None } else { most.map(|n| n + 1) };
            p += 1;
        }
        if !find(&pattern, &mut p, &url, &mut s, most) {
            return false;
        }
        if p == pattern.len() {
            return true;
        }
    }
}

/// `SearchForChars`: the plain part of `pattern` at `p`, up to its next wildcard, found in `url` from `s`, at most `most`
/// characters on (any for none). At the pattern's end only the url's end is found.
fn find(pattern: &[char], p: &mut usize, url: &[char], s: &mut usize, mut most: Option<usize>) -> bool {
    let (part, mut from) = (*p, *s);
    let mut escape = false;
    loop {
        if *p == pattern.len() {
            if *s == url.len() {
                return true;
            }
        } else {
            let c = pattern[*p];
            if !escape && matches!(c, '*' | '?') {
                return true;
            }
            if !escape && c == '\\' {
                escape = true;
                *p += 1;
                continue;
            }
            escape = false;
            if *s == url.len() {
                return false;
            }
            if c == url[*s] {
                *p += 1;
                *s += 1;
                continue;
            }
        }
        match most {
            Some(0) => return false,
            Some(n) => most = Some(n - 1),
            None => {}
        }
        *p = part;
        from = (from + 1).min(url.len());
        *s = from;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(value: Value) -> Vec<Map<String, Value>> {
        value.as_array().unwrap().iter().map(|mock| mock.as_object().unwrap().clone()).collect()
    }

    fn paused(url: &str, kind: &str, method: &str, headers: Value) -> Value {
        json!({ "requestId": "interception-job-1.0", "frameId": "F", "resourceType": kind, "request": { "url": url, "method": method, "headers": headers } })
    }

    #[test]
    fn a_pattern_matches_as_chromium_pauses_requests() {
        for (pattern, url, matched) in [
            ("*", "https://a.test/anything?at=all", true),
            ("https://api.test/users", "https://api.test/users", true),
            ("https://api.test/users", "https://api.test/users?page=2", false),
            ("https://api.test/users", "https://api.test/user", false),
            ("https://api.test/*", "https://api.test/users?id=1", true),
            ("https://api.test/*", "https://other.test/", false),
            ("*/api/*", "https://a.test/api/x", true),
            ("*/api/*", "https://a.test/apix", false),
            ("*.png", "https://a.test/i.png", true),
            ("*.png", "https://a.test/i.png?v=2", false),
            // A `?` is one character at most, as Chromium's matcher has it.
            ("https://a.test/v?/x", "https://a.test/v1/x", true),
            ("https://a.test/v?/x", "https://a.test/v/x", true),
            ("https://a.test/v?/x", "https://a.test/v12/x", false),
            ("https://a.test/v??/x", "https://a.test/v12/x", true),
            ("https://a.test/\\*", "https://a.test/*", true),
            ("https://a.test/\\*", "https://a.test/x", false),
            ("https://a.test/\\?", "https://a.test/?", true),
            ("", "", true),
            ("", "https://a.test/", false),
            ("*api*users*", "https://a.test/api/v1/users/7", true),
        ] {
            assert_eq!(matches(pattern, url), matched, "{pattern} on {url}");
        }
    }

    #[test]
    fn a_list_names_each_mock_it_cant_take_and_takes_the_ones_in_bounds() {
        let taken = parse(&list(json!([
            { "url": "https://api.test/*", "status": 201, "body": "{\"ok\":true}" },
            { "url": "*.txt", "body": "hello" },
            { "url": "*.bin", "body": "x", "contentType": "application/octet-stream" },
            { "url": "*/down", "fail": true },
            { "url": "*/empty", "fail": false, "status": null },
        ])))
        .unwrap();
        let kinds: Vec<(&str, &str)> = taken
            .iter()
            .map(|mock| match &mock.answer {
                Answer::Fulfill { content_type, .. } => (mock.url.as_str(), content_type.as_str()),
                Answer::Fail => (mock.url.as_str(), "fails"),
            })
            .collect();
        assert_eq!(kinds, [("https://api.test/*", "application/json"), ("*.txt", "text/plain"), ("*.bin", "application/octet-stream"), ("*/down", "fails"), ("*/empty", "text/plain")]);
        assert_eq!(taken[0].answer, Answer::Fulfill { status: 201, content_type: "application/json".into(), body: "eyJvayI6dHJ1ZX0=".into(), bytes: 11 });
        assert!(matches!(taken[4].answer, Answer::Fulfill { status: 200, bytes: 0, .. }), "a status of 200 and no body when they aren't given");
        assert_eq!(parse(&[]), Ok(vec![]));

        let refused = |mock: Value| parse(&list(json!([{ "url": "*" }, mock]))).unwrap_err();
        for (mock, named) in [
            (json!({ "status": 200 }), "mocks[1]: url has to be"),
            (json!({ "url": "" }), "url has to be"),
            (json!({ "url": "a".repeat(501) }), "url has to be"),
            (json!({ "url": "https://a.test/\n" }), "url has to be"),
            (json!({ "url": 7 }), "url has to be"),
            (json!({ "url": "*", "status": 99 }), "status has to be"),
            (json!({ "url": "*", "status": 600 }), "status has to be"),
            (json!({ "url": "*", "status": "200" }), "status has to be"),
            (json!({ "url": "*", "body": { "ok": true } }), "body has to be"),
            (json!({ "url": "*", "body": "a".repeat(BODY_MAX + 1) }), "body has to be"),
            (json!({ "url": "*", "contentType": "" }), "contentType has to be"),
            (json!({ "url": "*", "contentType": "text/plain\r\nSet-Cookie: a=b" }), "contentType has to be"),
            (json!({ "url": "*", "contentType": "a".repeat(101) }), "contentType has to be"),
            (json!({ "url": "*", "fail": true, "status": 500 }), "a mock that fails has no status"),
            (json!({ "url": "*", "fail": "yes" }), "fail has to be"),
            (json!({ "url": "*", "headers": {} }), "there is no headers"),
        ] {
            let why = refused(mock.clone());
            assert!(why.contains(named) && why.starts_with("mocks[1]"), "{mock}: {why}");
        }
        let both = parse(&list(json!([{ "url": "" }, { "url": "*", "status": 1 }]))).unwrap_err();
        assert!(both.contains("mocks[0]: url") && both.contains("mocks[1]: status"), "{both}");
        let edges = json!([{ "url": "a".repeat(500), "status": 100, "body": "a".repeat(BODY_MAX), "contentType": "a".repeat(100) }, { "url": "*", "status": 599 }]);
        assert!(parse(&list(edges)).is_ok());
    }

    /// Only the page's requests for data pause: Chromium's `XHR` is `fetch`, `XMLHttpRequest` and `EventSource`, and its
    /// `Fetch` would pause a prefetch of anything, a script too.
    #[test]
    fn the_patterns_pause_only_each_mocks_data_requests_and_none_turn_the_domain_off() {
        let mocks = parse(&list(json!([{ "url": "https://api.test/*", "body": "{}" }, { "url": "*.png", "fail": true }]))).unwrap();
        assert_eq!(
            enable(&mocks),
            (
                "Fetch.enable",
                json!({ "patterns": [
                    { "urlPattern": "https://api.test/*", "resourceType": "XHR", "requestStage": "Request" },
                    { "urlPattern": "*.png", "resourceType": "XHR", "requestStage": "Request" },
                ] })
            )
        );
        assert_eq!(enable(&[]), ("Fetch.disable", json!({})));
        let mut counted = Mocks { site: Some("https://app.test".into()), list: mocks };
        counted.list[1].hits = 3;
        assert_eq!(
            listed(&counted),
            json!([
                { "url": "https://api.test/*", "site": "https://app.test", "status": 200, "contentType": "application/json", "bytes": 2, "hits": 0 },
                { "url": "*.png", "site": "https://app.test", "fail": true, "hits": 3 },
            ])
        );
        assert_eq!(listed(&Mocks::default()), json!([]));
    }

    #[test]
    fn the_first_mock_that_matches_answers_and_everything_else_goes_on() {
        let mocks = parse(&list(json!([
            { "url": "https://api.test/users*", "status": 404, "body": "nope" },
            { "url": "https://api.test/*", "body": "{\"all\":1}" },
            { "url": "*.png", "fail": true },
        ])))
        .unwrap();
        let go_on = |paused: &Value| (None, "Fetch.continueRequest", json!({ "requestId": paused["requestId"] }));
        let users = paused("https://api.test/users/7", "XHR", "GET", json!({ "Origin": "https://app.test", "Accept": "*/*" }));
        assert_eq!(
            answer(&mocks, &users, true),
            Some((Some(0), "Fetch.fulfillRequest", json!({
                "requestId": "interception-job-1.0", "responseCode": 404, "body": "bm9wZQ==",
                "responseHeaders": [{ "name": "Content-Type", "value": "text/plain" }, { "name": "Access-Control-Allow-Origin", "value": "https://app.test" }],
            })))
        );
        // The same site's own request has no Origin to echo.
        let all = paused("https://api.test/items", "XHR", "GET", json!({}));
        assert_eq!(answer(&mocks, &all, true).map(|(at, method, params)| (at, method, params["responseHeaders"].clone())), Some((Some(1), "Fetch.fulfillRequest", json!([{ "name": "Content-Type", "value": "application/json" }]))));
        let picture = paused("https://cdn.test/a.png", "XHR", "GET", json!({}));
        assert_eq!(answer(&mocks, &picture, true), Some((Some(2), "Fetch.failRequest", json!({ "requestId": "interception-job-1.0", "errorReason": "Failed" }))));
        // Nothing matches.
        let other = paused("https://other.test/", "XHR", "GET", json!({}));
        assert_eq!(answer(&mocks, &other, true), Some(go_on(&other)));
        // Only data is faked, whatever paused the request: a page itself, the main frame's or a frame's, is the real one,
        // and so is a script, a style sheet or a prefetch (Chromium's `Fetch`), which would run or show as the site's own.
        for kind in ["Document", "Script", "Stylesheet", "Image", "Font", "Media", "Fetch", "Other", "Ping", "Manifest", ""] {
            for url in ["https://api.test/users/7", "https://cdn.test/a.png"] {
                let loaded = paused(url, kind, "GET", json!({}));
                assert_eq!(answer(&mocks, &loaded, true), Some(go_on(&loaded)), "{kind} {url}");
            }
        }
        // No mock answers on a page they may not (a site signed in with imported cookies, a page that showed a password).
        assert_eq!(answer(&mocks, &users, false), Some(go_on(&users)));
        assert_eq!(answer(&mocks, &json!({ "request": { "url": "https://api.test/x" } }), true), None, "no request to answer");
    }

    #[test]
    fn a_preflight_for_a_mocked_address_is_let_through_with_what_it_asked() {
        let mocks = parse(&list(json!([{ "url": "https://api.test/*", "body": "{}" }]))).unwrap();
        let asked = json!({ "origin": "https://app.test", "access-control-request-method": "PUT", "Access-Control-Request-Headers": "content-type,x-token" });
        // It has the type of the request it is for.
        let preflight = paused("https://api.test/items/1", "XHR", "OPTIONS", asked.clone());
        let expected = json!({
            "requestId": "interception-job-1.0", "responseCode": 204,
            "responseHeaders": [
                { "name": "Access-Control-Allow-Origin", "value": "https://app.test" },
                { "name": "Access-Control-Allow-Methods", "value": "PUT" },
                { "name": "Access-Control-Allow-Headers", "value": "content-type,x-token" },
            ],
        });
        assert_eq!(answer(&mocks, &preflight, true), Some((None, "Fetch.fulfillRequest", expected.clone())), "it answers no request of the page's, so it is no hit");
        assert_eq!(answer(&mocks, &paused("https://api.test/items/1", "Preflight", "OPTIONS", asked), true), Some((None, "Fetch.fulfillRequest", expected)));
        // An OPTIONS request of the page's own is answered by the mock.
        let own = paused("https://api.test/items/1", "XHR", "OPTIONS", json!({}));
        assert_eq!(answer(&mocks, &own, true).map(|(at, _, params)| (at, params["responseCode"].clone())), Some((Some(0), json!(200))));
        // Not for an address no mock has.
        let elsewhere = paused("https://other.test/", "Preflight", "OPTIONS", json!({ "Origin": "https://app.test", "Access-Control-Request-Method": "PUT" }));
        assert_eq!(answer(&mocks, &elsewhere, true).map(|(_, method, _)| method), Some("Fetch.continueRequest"));
    }
}
