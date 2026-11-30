//! A `styles` command's answer, made of what the DevTools protocol's `CSS` domain says of one element: the rules that match
//! it, the strongest first, with where each is and which of its declarations another one overrides, and a few of its
//! computed values. Only the page's own rules: not the browser's defaults, nor what an extension put in the page.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

/// What a style sheet's rules are named by: its file, and the line it begins at in it (a `<style>`'s, in the page).
pub type Sheets = HashMap<String, (String, i64)>;

const RULES_MAX: usize = 40;
const DECLARATIONS_MAX: usize = 30;
const COMPUTED_MAX: usize = 60;
const TEXT_MAX: usize = 300;

/// The computed values always told.
const ALWAYS: [&str; 4] = ["display", "position", "width", "height"];

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().chars().take(TEXT_MAX).collect()
}

/// A style sheet's id and how its rules are named, from the `header` of its `CSS.styleSheetAdded`: its file's own name, never
/// the address' query.
pub fn sheet(header: &Value) -> Option<(String, (String, i64))> {
    let url = header["sourceURL"].as_str().unwrap_or_default();
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let file = match path.rsplit('/').next().unwrap_or_default() {
        _ if header["isInline"] == true => "<style>".to_owned(),
        _ if header["isConstructed"] == true || url.starts_with("data:") => "constructed".to_owned(),
        "" => "stylesheet".to_owned(),
        file => file.chars().take(TEXT_MAX).collect(),
    };
    Some((header["styleSheetId"].as_str()?.to_owned(), (file, header["startLine"].as_i64().unwrap_or(0))))
}

/// One declaration as the rule has it, and the longhands it sets.
struct Declaration {
    name: String,
    value: String,
    important: bool,
    longhands: Vec<String>,
    overridden: bool,
}

/// One matched rule.
struct Rule {
    selector: String,
    source: String,
    media: Vec<String>,
    layer: Vec<String>,
    declarations: Vec<Declaration>,
}

/// The declarations of a CDP `CSSStyle`, as written: it also lists what each shorthand comes to, with no `text`.
fn declarations(style: &Value) -> Vec<Declaration> {
    let of = |property: &Value| {
        let name = property["name"].as_str().unwrap_or_default().to_owned();
        let longhands: Vec<String> = property["longhandProperties"].as_array().into_iter().flatten().filter_map(|one| one["name"].as_str().map(str::to_owned)).collect();
        Declaration {
            value: property["value"].as_str().unwrap_or_default().trim_end_matches("!important").trim_end().chars().take(TEXT_MAX).collect(),
            important: property["important"] == true,
            longhands: if longhands.is_empty() { vec![name.clone()] } else { longhands },
            overridden: false,
            name,
        }
    };
    let written = |property: &&Value| property.get("text").is_some() && property["parsedOk"] != false && property["disabled"] != true;
    style["cssProperties"].as_array().into_iter().flatten().filter(written).map(of).collect()
}

/// The inline style and the page's rules of a `CSS.getMatchedStylesForNode` answer, the strongest first.
fn rules(matched: &Value, sheets: &Sheets) -> Vec<Rule> {
    let texts = |list: &Value, unnamed: &str| list.as_array().into_iter().flatten().map(|one| text(&one["text"])).map(|text| if text.is_empty() { unnamed.to_owned() } else { text }).collect();
    let of = |matched: &Value| {
        let rule = matched.get("rule").filter(|rule| rule["origin"] == "regular")?;
        let (file, starts) = rule["styleSheetId"].as_str().and_then(|id| sheets.get(id)).map_or(("stylesheet", 0), |(file, starts)| (file.as_str(), *starts));
        let line = rule["style"]["range"]["startLine"].as_i64().unwrap_or(0) + starts + 1;
        Some(Rule {
            selector: text(&rule["selectorList"]["text"]),
            source: format!("{file}:{line}"),
            media: texts(&rule["media"], ""),
            layer: texts(&rule["layers"], "(anonymous)"),
            declarations: declarations(&rule["style"]),
        })
    };
    let inline = matched.get("inlineStyle").map(declarations).filter(|inline| !inline.is_empty());
    let inline = inline.map(|declarations| Rule { selector: "element.style".into(), source: "inline".into(), media: vec![], layer: vec![], declarations });
    // Chromium lists them weakest first.
    inline.into_iter().chain(matched["matchedCSSRules"].as_array().into_iter().flatten().rev().filter_map(of)).collect()
}

/// Marks each declaration whose every longhand a stronger one sets: an important one is stronger than any other, and among
/// important ones the layer that is weakest otherwise is the strongest, an inline style before any.
fn mark(rules: &mut [Rule]) {
    let mut order: Vec<usize> = (0..rules.len()).collect();
    // The layers' order turned around, the rules of one layer (a run of them, as Chromium sorts them) as they are.
    let mut layers = vec![0usize];
    for at in 1..rules.len() {
        let same = rules[at - 1].source != "inline" && rules[at].layer == rules[at - 1].layer;
        layers.push(layers[at - 1] + usize::from(!same));
    }
    order.sort_by_key(|at| (rules[*at].source != "inline", std::cmp::Reverse(layers[*at])));
    let mut set = HashSet::new();
    let normal = 0..rules.len();
    for (important, at) in order.into_iter().map(|at| (true, at)).chain(normal.map(|at| (false, at))) {
        // The last one of a rule wins over those before it.
        for declaration in rules[at].declarations.iter_mut().rev().filter(|declaration| declaration.important == important) {
            declaration.overridden = declaration.longhands.iter().all(|name| set.contains(name));
            set.extend(declaration.longhands.iter().cloned());
        }
    }
}

/// The answer: `{ computed, rules }`, from what `CSS.getMatchedStylesForNode` and `CSS.getComputedStyleForNode` answered.
pub fn shaped(matched: &Value, computed: &Value, sheets: &Sheets, properties: &[String]) -> Value {
    let mut rules = rules(matched, sheets);
    mark(&mut rules);
    let values: HashMap<&str, &Value> = computed["computedStyle"].as_array().into_iter().flatten().filter_map(|one| Some((one["name"].as_str()?, &one["value"]))).collect();
    let set = rules.iter().flat_map(|rule| &rule.declarations).flat_map(|declaration| &declaration.longhands);
    let mut told = Map::new();
    for name in ALWAYS.into_iter().chain(properties.iter().map(String::as_str)).chain(set.map(String::as_str)) {
        if let Some(value) = values.get(name).filter(|_| told.len() < COMPUTED_MAX) {
            told.insert(name.to_owned(), json!(text(value)));
        }
    }
    let rules: Vec<Value> = rules
        .iter()
        .take(RULES_MAX)
        .map(|rule| {
            let declarations: Vec<Value> = rule
                .declarations
                .iter()
                .take(DECLARATIONS_MAX)
                .map(|declaration| {
                    let mut one = json!({ "name": declaration.name.chars().take(TEXT_MAX).collect::<String>(), "value": declaration.value });
                    for (key, is) in [("important", declaration.important), ("overridden", declaration.overridden)] {
                        if is {
                            one[key] = json!(true);
                        }
                    }
                    one
                })
                .collect();
            let mut one = json!({ "selector": rule.selector, "source": rule.source, "declarations": declarations });
            for (key, list) in [("media", &rule.media), ("layer", &rule.layer)] {
                if !list.is_empty() {
                    one[key] = json!(list);
                }
            }
            one
        })
        .collect();
    json!({ "computed": told, "rules": rules })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A property as Chromium 158 lists one written in a rule.
    fn written(name: &str, value: &str, important: bool, longhands: &[(&str, &str)]) -> Value {
        let full = if important { format!("{value} !important") } else { value.to_owned() };
        let mut property = json!({ "name": name, "value": full, "implicit": false, "text": format!("{name}: {full};"), "disabled": false, "range": {} });
        if important {
            property["important"] = json!(true);
        }
        if !longhands.is_empty() {
            property["longhandProperties"] = longhands.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect();
        }
        property
    }

    fn rule(selector: &str, sheet: &str, line: i64, layers: &[&str], properties: Vec<Value>) -> Value {
        let layers: Vec<Value> = layers.iter().map(|name| json!({ "text": name })).collect();
        let style = json!({ "styleSheetId": sheet, "cssProperties": properties, "shorthandEntries": [], "range": { "startLine": line, "startColumn": 8 } });
        json!({ "rule": { "styleSheetId": sheet, "origin": "regular", "selectorList": { "text": selector }, "media": [], "layers": layers, "style": style }, "matchingSelectors": [0] })
    }

    fn sheets() -> Sheets {
        let inline = json!({ "styleSheetId": "s3", "sourceURL": "http://127.0.0.1/p?token=abc", "isInline": true, "startLine": 3 });
        let constructed = json!({ "styleSheetId": "s1", "sourceURL": "", "isInline": false, "isConstructed": true, "startLine": 0 });
        let linked = json!({ "styleSheetId": "s5", "sourceURL": "http://127.0.0.1/css/main.css?token=abc", "isInline": false, "isConstructed": false, "startLine": 0 });
        [inline, constructed, linked].iter().filter_map(sheet).collect()
    }

    /// Chromium's answer for a button, weakest first: the browser's rule, then the layers in order, then the rest, each
    /// property as written followed by what it comes to.
    fn matched() -> Value {
        let mut margins = written("margin", "0 auto", false, &[("margin-top", "0px"), ("margin-right", "auto")]);
        margins["range"] = json!({ "startLine": 2 });
        let mut broken = written("nonsense", "1", false, &[]);
        broken["parsedOk"] = json!(false);
        let mut wide = rule("button.btn", "s3", 2, &[], vec![margins, broken, json!({ "name": "margin-top", "value": "0px" }), json!({ "name": "margin-right", "value": "auto" })]);
        wide["rule"]["media"] = json!([{ "text": "(min-width: 10px)", "source": "mediaRule" }]);
        let mut browsers = rule("button", "ua", 0, &[], vec![written("color", "buttontext", false, &[])]);
        browsers["rule"]["origin"] = json!("user-agent");
        let mut extensions = rule(".btn", "x", 0, &[], vec![written("color", "pink", false, &[])]);
        extensions["rule"]["origin"] = json!("injected");
        json!({
            "inlineStyle": { "cssProperties": [written("color", "blue", false, &[]), json!({ "name": "color", "value": "blue" })], "range": {} },
            "matchedCSSRules": [
                browsers,
                rule("button", "s5", 2, &["base"], vec![written("color", "red", true, &[]), written("font-size", "10px", false, &[])]),
                rule("button", "s5", 4, &["theme"], vec![written("color", "green", true, &[]), written("font-size", "12px", false, &[])]),
                rule("button", "s5", 5, &[""], vec![written("font-weight", "700", false, &[])]),
                rule(".btn", "s1", 0, &[], vec![written("margin-top", "1px", false, &[]), written("font-size", "14px", false, &[]), written("font-size", "15px", false, &[])]),
                extensions,
                wide,
            ],
        })
    }

    #[test]
    fn the_rules_come_strongest_first_with_where_they_are_and_what_is_overridden() {
        let computed = json!({ "computedStyle": [
            { "name": "display", "value": "block" }, { "name": "width", "value": "80px" }, { "name": "color", "value": "rgb(255, 0, 0)" }, { "name": "opacity", "value": "1" },
            { "name": "margin-top", "value": "0px" }, { "name": "margin-right", "value": "12px" }, { "name": "cursor", "value": "auto" },
        ] });
        let answer = shaped(&matched(), &computed, &sheets(), &["opacity".into(), "nothing".into()]);
        assert_eq!(answer["computed"], json!({ "display": "block", "width": "80px", "opacity": "1", "color": "rgb(255, 0, 0)", "margin-top": "0px", "margin-right": "12px" }));
        assert_eq!(
            answer["rules"],
            json!([
                { "selector": "element.style", "source": "inline", "declarations": [{ "name": "color", "value": "blue", "overridden": true }] },
                { "selector": "button.btn", "source": "<style>:6", "media": ["(min-width: 10px)"], "declarations": [{ "name": "margin", "value": "0 auto" }] },
                { "selector": ".btn", "source": "constructed:1", "declarations": [
                    { "name": "margin-top", "value": "1px", "overridden": true }, { "name": "font-size", "value": "14px", "overridden": true }, { "name": "font-size", "value": "15px" },
                ] },
                { "selector": "button", "source": "main.css:6", "layer": ["(anonymous)"], "declarations": [{ "name": "font-weight", "value": "700" }] },
                // An important one of a later layer loses to one of an earlier layer.
                { "selector": "button", "source": "main.css:5", "layer": ["theme"], "declarations": [
                    { "name": "color", "value": "green", "important": true, "overridden": true }, { "name": "font-size", "value": "12px", "overridden": true },
                ] },
                { "selector": "button", "source": "main.css:3", "layer": ["base"], "declarations": [
                    { "name": "color", "value": "red", "important": true }, { "name": "font-size", "value": "10px", "overridden": true },
                ] },
            ])
        );
    }

    /// An inline important one is the strongest of all, and a shorthand only partly overridden isn't overridden.
    #[test]
    fn an_important_inline_style_wins_and_a_shorthand_counts_by_its_longhands() {
        let matched = json!({
            "inlineStyle": { "cssProperties": [written("color", "blue", true, &[]), written("margin-top", "3px", false, &[])] },
            "matchedCSSRules": [rule("p", "s5", 0, &["base"], vec![written("color", "red", true, &[]), written("margin", "1px", false, &[("margin-top", "1px"), ("margin-left", "1px")])])],
        });
        let answer = shaped(&matched, &json!({}), &sheets(), &[]);
        assert_eq!(answer["rules"][0]["declarations"][0], json!({ "name": "color", "value": "blue", "important": true }));
        assert_eq!(answer["rules"][1]["declarations"], json!([{ "name": "color", "value": "red", "important": true, "overridden": true }, { "name": "margin", "value": "1px" }]));
        assert_eq!(answer["computed"], json!({}));
    }

    #[test]
    fn the_answer_is_cut_to_so_many_rules_declarations_and_characters() {
        let many = (0..50).map(|n| written(&format!("--v{n}"), &"x".repeat(400), false, &[])).collect::<Vec<_>>();
        let matched = json!({ "matchedCSSRules": (0..50).map(|_| rule(&".a".repeat(400), "gone", 0, &[], many.clone())).collect::<Vec<_>>() });
        let computed = json!({ "computedStyle": (0..50).map(|n| json!({ "name": format!("--v{n}"), "value": "y".repeat(400) })).chain((0..50).map(|n| json!({ "name": format!("--w{n}"), "value": "1" }))).collect::<Vec<_>>() });
        let asked: Vec<String> = (0..40).map(|n| format!("--w{n}")).collect();
        let answer = shaped(&matched, &computed, &sheets(), &asked);
        assert_eq!(answer["rules"].as_array().map(Vec::len), Some(RULES_MAX));
        assert_eq!(answer["rules"][0]["declarations"].as_array().map(Vec::len), Some(DECLARATIONS_MAX));
        assert_eq!((answer["rules"][0]["selector"].as_str().map(str::len), answer["rules"][0]["declarations"][0]["value"].as_str().map(str::len)), (Some(TEXT_MAX), Some(TEXT_MAX)));
        assert_eq!(answer["rules"][0]["source"], "stylesheet:1", "a sheet it wasn't told of");
        let told = answer["computed"].as_object().unwrap();
        assert_eq!((told.len(), told["--v0"].as_str().map(str::len)), (COMPUTED_MAX, Some(TEXT_MAX)));
    }
}
