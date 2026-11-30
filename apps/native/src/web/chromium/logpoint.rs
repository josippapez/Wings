//! The logpoints a `logpoints` command sets in a page's scripts: the list as it is checked, which scripts each is in, and the
//! breakpoint's condition that logs and never stops the page.
//!
//! A logpoint is an agent's code in the page's own world, run where its line runs, with what that line can see. So each is
//! set in one script of one document (`Debugger.setBreakpoint`), once that document was checked as it is for an agent's script:
//! `Debugger.setBreakpointByUrl` would set it in every script of that address in the page, a Wings world's and an extension's
//! content script too, and in the next document before its password field is there.

use serde_json::{Map, Value, json};

/// The most characters of a point's `url` and `expression`, and its highest line and column.
const URL_MAX: usize = 1000;
const EXPRESSION_MAX: usize = 500;
const PLACE_MAX: u64 = 10_000_000;

/// The most scripts of a document that points are set in.
const SCRIPTS_MAX: usize = 200;

/// What an error says a point may have.
const KEYS: &str = "url, line, column and expression";

/// One logpoint.
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    /// The script's address, or how it ends (`named`).
    pub url: String,
    /// From 1, as an editor counts them.
    pub line: u64,
    pub column: Option<u64>,
    pub expression: String,
    /// The breakpoints it is now, one for each script it is in.
    pub bound: Vec<String>,
}

/// The logpoints in force and where.
#[derive(Debug, Default)]
pub struct Points {
    /// Which of the lists set it is, counted from 1.
    pub set: u64,
    /// The origin of the page they were set on (`https://host:port`), the only one they hold on.
    pub site: Option<String>,
    pub list: Vec<Point>,
    /// The scripts of the main frame's document they are in.
    pub scripts: Vec<Script>,
    /// The document (`Contexts::doc`) that was checked and that they are set in.
    pub armed: Option<u64>,
}

impl Points {
    /// Another document came: they are set in none of its scripts, until it is checked.
    pub fn new_document(&mut self) {
        self.armed = None;
        self.scripts.clear();
        self.list.iter_mut().for_each(|point| point.bound.clear());
    }

    /// Keeps `script` if a point is in it: whether one is.
    pub fn keep(&mut self, script: &Script) -> bool {
        let wanted = self.scripts.len() < SCRIPTS_MAX && self.list.iter().any(|point| point.is_in(script));
        if wanted {
            self.scripts.push(script.clone());
        }
        wanted
    }
}

/// A script Chromium told of (`Debugger.scriptParsed`): its lines from 0, as the document it is in counts them.
#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    pub id: String,
    pub url: String,
    pub context: i64,
    lines: [u64; 2],
}

impl Script {
    /// The script `params` tells of, or none for what isn't JavaScript.
    pub fn of(params: &Value) -> Option<Self> {
        if params["scriptLanguage"].as_str().is_some_and(|language| language != "JavaScript") {
            return None;
        }
        let text = |key: &str| params[key].as_str().map(str::to_owned);
        Some(Self { id: text("scriptId")?, url: text("url")?, context: params["executionContextId"].as_i64()?, lines: [params["startLine"].as_u64()?, params["endLine"].as_u64()?] })
    }
}

impl Point {
    /// Whether it is in `script`: of its address, and a line of it (a page's inline scripts all have the page's address).
    pub fn is_in(&self, script: &Script) -> bool {
        named(&script.url, &self.url) && (script.lines[0]..=script.lines[1]).contains(&(self.line - 1))
    }

    /// The request that sets it in `script`.
    pub fn request(&self, script: &Script) -> Value {
        let mut location = json!({ "scriptId": script.id, "lineNumber": self.line - 1 });
        if let Some(column) = self.column {
            location["columnNumber"] = json!(column - 1);
        }
        json!({ "location": location, "condition": self.condition() })
    }

    /// What the breakpoint's condition is: it logs, or logs why it couldn't, and is false. One written to close the
    /// parentheses and come out true stops nothing either, as the page skips every pause (`agent::logpoints`). One that
    /// doesn't parse is an exception in the page's console, as Chromium tells every condition's.
    fn condition(&self) -> String {
        let name = self.url.split(['?', '#']).next().unwrap_or_default().rsplit('/').next().unwrap_or_default();
        let name: String = name.chars().take(100).collect();
        let said = serde_json::to_string(&format!("[logpoint {name}:{}]", self.line)).expect("a string is JSON");
        let expression = &self.expression;
        // The expression on a line of its own: a comment at its end would take what follows.
        format!("(() => {{ try {{ console.log({said}, (\n{expression}\n)); }} catch (error) {{ console.log({said}, \"threw: \" + error); }} return false; }})()")
    }
}

/// Whether the script at `url` is the one a point names as `wanted`: that address, or one that ends with it after a `/`,
/// with or without its query.
fn named(url: &str, wanted: &str) -> bool {
    let plain = url.split(['?', '#']).next().unwrap_or_default();
    [url, plain].into_iter().any(|url| url.strip_suffix(wanted).is_some_and(|before| before.is_empty() || before.ends_with('/') || wanted.starts_with('/')))
}

/// The points `list` sets, or an error that names each one it can't take and why.
pub fn parse(list: &[Map<String, Value>]) -> Result<Vec<Point>, String> {
    let (mut points, mut wrong): (Vec<Point>, Vec<String>) = Default::default();
    for (at, given) in list.iter().enumerate() {
        match one(given) {
            Ok(point) if points.iter().any(|other| (&other.url, other.line, other.column) == (&point.url, point.line, point.column)) => {
                wrong.push(format!("points[{at}]: there is one at that place already"));
            }
            Ok(point) => points.push(point),
            Err(why) => wrong.push(format!("points[{at}]: {why}")),
        }
    }
    if wrong.is_empty() { Ok(points) } else { Err(wrong.join("; ")) }
}

fn one(given: &Map<String, Value>) -> Result<Point, String> {
    if let Some(key) = given.keys().find(|key| !["url", "line", "column", "expression"].contains(&key.as_str())) {
        return Err(format!("there is no {key}, only {KEYS}"));
    }
    let line_breaks = |text: &str| text.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'));
    let text = |key: &str, most: usize| given.get(key).and_then(Value::as_str).filter(|text| (1..=most).contains(&text.chars().count()) && !line_breaks(text)).map(str::to_owned);
    let place = |key: &str| given.get(key).and_then(Value::as_u64).filter(|place| (1..=PLACE_MAX).contains(place));
    Ok(Point {
        url: text("url", URL_MAX).ok_or(format!("url has to be a script's address, or how it ends, of 1 to {URL_MAX} characters"))?,
        line: place("line").ok_or(format!("line has to be a whole number from 1 to {PLACE_MAX}"))?,
        column: match given.get("column") {
            None | Some(Value::Null) => None,
            Some(_) => Some(place("column").ok_or(format!("column has to be a whole number from 1 to {PLACE_MAX}"))?),
        },
        expression: text("expression", EXPRESSION_MAX).ok_or(format!("expression has to be JavaScript of 1 to {EXPRESSION_MAX} characters on one line"))?,
        bound: Vec::new(),
    })
}

/// The points in force, as a `logpoints` command answers them, each with the site it holds on and in how many scripts it
/// is now: none for one whose script isn't loaded, or whose page isn't checked yet.
pub fn listed(points: &Points) -> Value {
    let entry = |point: &Point| json!({ "url": point.url, "line": point.line, "column": point.column, "expression": point.expression, "site": points.site, "bound": point.bound.len() });
    Value::Array(points.list.iter().map(entry).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(value: Value) -> Vec<Map<String, Value>> {
        value.as_array().unwrap().iter().map(|point| point.as_object().unwrap().clone()).collect()
    }

    fn script(url: &str, start: u64, end: u64) -> Script {
        Script::of(&json!({ "scriptId": "7", "url": url, "executionContextId": 3, "startLine": start, "endLine": end, "scriptLanguage": "JavaScript" })).unwrap()
    }

    #[test]
    fn a_list_names_each_point_it_cant_take_and_takes_the_ones_in_bounds() {
        let taken = parse(&list(json!([{ "url": "app.js", "line": 3, "expression": "x", "column": null }, { "url": "app.js", "line": 3, "column": 9, "expression": "y // why" }]))).unwrap();
        assert_eq!((taken[0].column, taken[1].column), (None, Some(9)));
        let refused = |point: Value| parse(&list(json!([{ "url": "a.js", "line": 1, "expression": "1" }, point]))).unwrap_err();
        for (point, named) in [
            (json!({ "line": 1, "expression": "1" }), "url has to be"),
            (json!({ "url": "", "line": 1, "expression": "1" }), "url has to be"),
            (json!({ "url": "a".repeat(1001), "line": 1, "expression": "1" }), "url has to be"),
            (json!({ "url": "a.js", "expression": "1" }), "line has to be"),
            (json!({ "url": "a.js", "line": 0, "expression": "1" }), "line has to be"),
            (json!({ "url": "a.js", "line": 10_000_001, "expression": "1" }), "line has to be"),
            (json!({ "url": "a.js", "line": 1.5, "expression": "1" }), "line has to be"),
            (json!({ "url": "a.js", "line": 1, "column": 0, "expression": "1" }), "column has to be"),
            (json!({ "url": "a.js", "line": 2 }), "expression has to be"),
            (json!({ "url": "a.js", "line": 2, "expression": "" }), "expression has to be"),
            (json!({ "url": "a.js", "line": 2, "expression": "a".repeat(501) }), "expression has to be"),
            (json!({ "url": "a.js", "line": 2, "expression": "a\nb" }), "expression has to be"),
            (json!({ "url": "a.js", "line": 2, "expression": "a\u{2028}b" }), "expression has to be"),
            (json!({ "url": "a.js", "line": 2, "expression": "1", "condition": "x" }), "there is no condition"),
            (json!({ "url": "a.js", "line": 1, "expression": "other" }), "there is one at that place already"),
        ] {
            let why = refused(point.clone());
            assert!(why.starts_with("points[1]") && why.contains(named), "{point}: {why}");
        }
        assert!(parse(&list(json!([{ "url": "a".repeat(1000), "line": 10_000_000, "column": 10_000_000, "expression": "a".repeat(500) }]))).is_ok());
    }

    #[test]
    fn a_point_is_in_the_script_its_address_names_and_the_lines_it_has() {
        let point = |url: &str, line: u64| Point { url: url.into(), line, column: None, expression: "1".into(), bound: vec![] };
        let whole = |url: &str| script(url, 0, 99);
        for (wanted, url, in_it) in [
            ("https://a.test/app.js", "https://a.test/app.js", true),
            ("app.js", "https://a.test/static/app.js", true),
            ("static/app.js", "https://a.test/static/app.js", true),
            ("/app.js", "https://a.test/static/app.js", true),
            ("app.js", "https://a.test/static/app.js?v=3", true),
            ("app.js?v=3", "https://a.test/static/app.js?v=3", true),
            ("app.js", "https://a.test/myapp.js", false),
            ("app.js", "https://a.test/app.js/other.js", false),
            ("App.tsx", "webpack-internal:///./src/App.tsx", true),
        ] {
            assert_eq!(point(wanted, 1).is_in(&whole(url)), in_it, "{wanted} in {url}");
        }
        // A page's inline scripts all have its address: only the one with that line.
        let inline = script("https://a.test/", 10, 20);
        assert!(!point("https://a.test/", 10).is_in(&inline) && point("https://a.test/", 11).is_in(&inline) && point("https://a.test/", 21).is_in(&inline) && !point("https://a.test/", 22).is_in(&inline));
        assert_eq!(Script::of(&json!({ "scriptId": "8", "url": "a.wasm", "executionContextId": 3, "startLine": 0, "endLine": 0, "scriptLanguage": "WebAssembly" })), None);
    }

    #[test]
    fn a_condition_logs_and_ends_false_and_its_name_is_a_json_string() {
        let point = Point { url: "https://a.test/x/a\"b.js?q=1".into(), line: 12, column: Some(4), expression: "user.id // it".into(), bound: vec![] };
        let request = point.request(&script("https://a.test/x/a\"b.js?q=1", 0, 99));
        assert_eq!(request["location"], json!({ "scriptId": "7", "lineNumber": 11, "columnNumber": 3 }));
        let condition = request["condition"].as_str().unwrap();
        assert!(condition.contains("console.log(\"[logpoint a\\\"b.js:12]\", (\nuser.id // it\n))"), "{condition}");
        assert!(condition.contains("\"threw: \" + error") && condition.ends_with("return false; })()"), "{condition}");
        let plain = Point { column: None, ..point };
        assert_eq!(plain.request(&script("a", 0, 1))["location"], json!({ "scriptId": "7", "lineNumber": 11 }));
    }

    #[test]
    fn another_document_unsets_them_and_only_scripts_they_are_in_are_kept() {
        let mut points = Points { set: 1, site: Some("https://a.test".into()), list: parse(&list(json!([{ "url": "app.js", "line": 3, "expression": "x" }]))).unwrap(), ..Default::default() };
        assert!(points.keep(&script("https://a.test/app.js", 0, 9)) && !points.keep(&script("https://a.test/other.js", 0, 9)));
        points.list[0].bound.push("b1".into());
        points.armed = Some(4);
        assert_eq!(listed(&points), json!([{ "url": "app.js", "line": 3, "column": null, "expression": "x", "site": "https://a.test", "bound": 1 }]));
        points.new_document();
        assert_eq!((points.armed, points.scripts.len(), listed(&points)[0]["bound"].clone()), (None, 0, json!(0)));
        let many = (0..SCRIPTS_MAX + 5).filter(|_| points.keep(&script("https://a.test/app.js", 0, 9))).count();
        assert_eq!(many, SCRIPTS_MAX);
    }
}
