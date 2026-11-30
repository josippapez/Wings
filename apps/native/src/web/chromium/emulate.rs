//! What an `emulate` command has a page take itself to show on: the `set` it was sent as the settings in force, and those
//! as the requests of the DevTools protocol. Chromium keeps them for the page's channel until they are set again, through a
//! navigation to another site, which another process shows, and through a crash (measured in 158), so nothing sends them
//! again as the page moves.

use serde_json::{Map, Value, json};

/// The settings that are one of a few words.
const WORDS: [(&str, &[&str]); 6] = [
    ("colorScheme", &["light", "dark"]),
    ("reducedMotion", &["reduce", "no-preference"]),
    ("forcedColors", &["active", "none"]),
    ("contrast", &["more", "less", "custom", "no-preference"]),
    ("media", &["print", "screen"]),
    ("network", &["offline", "slow-3g", "fast-3g", "slow-4g", "fast-4g"]),
];

/// The media feature each is, all of which `Emulation.setEmulatedMedia` takes in one call, with `media`.
const FEATURES: [(&str, &str); 4] =
    [("colorScheme", "prefers-color-scheme"), ("reducedMotion", "prefers-reduced-motion"), ("forcedColors", "forced-colors"), ("contrast", "prefers-contrast")];

/// What an error says there is.
const KNOWN: &str = "viewport, colorScheme, reducedMotion, forcedColors, contrast, media, network, cpu, userAgent and reset";

const USER_AGENT_MAX: usize = 500;

/// The settings in force once `set` is applied to `now`: a key given as null goes, one not given stays, and `reset: true`
/// takes all of them off first. An error names every key that isn't known or can't be what it is.
pub fn merged(now: &Map<String, Value>, set: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let mut next = if set.get("reset") == Some(&Value::Bool(true)) { Map::new() } else { now.clone() };
    let mut wrong = Vec::new();
    for (key, value) in set {
        match setting(key, value) {
            Ok(Some(value)) => drop(next.insert(key.clone(), value)),
            Ok(None) => drop(next.remove(key)),
            Err(why) => wrong.push(why),
        }
    }
    if wrong.is_empty() { Ok(next) } else { Err(wrong.join("; ")) }
}

/// What is kept of `key` set to `value`: nothing for null, or why it can't be that.
fn setting(key: &str, value: &Value) -> Result<Option<Value>, String> {
    let words = WORDS.iter().find(|(name, _)| *name == key).map(|(_, words)| *words);
    let allowed = match (key, words) {
        ("reset", _) if value.is_boolean() || value.is_null() => return Ok(None),
        ("reset", _) => return Err("reset has to be true or false".into()),
        ("viewport" | "cpu" | "userAgent", _) | (_, Some(_)) if value.is_null() => return Ok(None),
        ("viewport", _) => return viewport(value).map(Some),
        ("cpu", _) => value.as_f64().is_some_and(|rate| (1.0..=20.0).contains(&rate)).then_some(()).ok_or("a number from 1 to 20".to_owned()),
        ("userAgent", _) => {
            let plain = |text: &str| !text.is_empty() && text.chars().count() <= USER_AGENT_MAX && !text.chars().any(char::is_control);
            value.as_str().is_some_and(plain).then_some(()).ok_or(format!("a text of 1 to {USER_AGENT_MAX} characters on one line"))
        }
        (_, Some(words)) => words.iter().any(|word| value == word).then_some(()).ok_or(words.join(", ")),
        (_, None) => return Err(format!("there is no {key}, only {KNOWN}")),
    };
    allowed.map(|()| Some(value.clone())).map_err(|what| format!("{key} has to be {what}, or null"))
}

fn viewport(value: &Value) -> Result<Value, String> {
    let given = value.as_object().ok_or("viewport has to be { width, height, scale, mobile, touch }, or null")?;
    if let Some(key) = given.keys().find(|key| !["width", "height", "scale", "mobile", "touch"].contains(&key.as_str())) {
        return Err(format!("viewport has no {key}, only width, height, scale, mobile and touch"));
    }
    let side = |key: &str| given.get(key).and_then(Value::as_u64).filter(|side| (200..=4000).contains(side)).ok_or(format!("viewport.{key} has to be a whole number from 200 to 4000"));
    let flag = |key: &str| match given.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(flag) => flag.as_bool().ok_or(format!("viewport.{key} has to be true or false")),
    };
    let mut kept = json!({ "width": side("width")?, "height": side("height")?, "mobile": flag("mobile")?, "touch": flag("touch")? });
    if let Some(scale) = given.get("scale").filter(|scale| !scale.is_null()) {
        kept["scale"] = scale.as_f64().filter(|scale| (0.5..=4.0).contains(scale)).map(|scale| json!(scale)).ok_or("viewport.scale has to be a number from 0.5 to 4")?;
    }
    Ok(kept)
}

/// The request that has the page's view be as the settings in force say, or as it is.
pub fn view(now: &Map<String, Value>) -> (&'static str, Value) {
    match now.get("viewport") {
        // A scale of 0 is the screen's own.
        Some(view) => (
            "Emulation.setDeviceMetricsOverride",
            json!({ "width": view["width"], "height": view["height"], "deviceScaleFactor": view.get("scale").unwrap_or(&json!(0)), "mobile": view["mobile"] }),
        ),
        None => ("Emulation.clearDeviceMetricsOverride", json!({})),
    }
}

/// The requests that put in force what `set` names of the settings `now`, all of them for a reset.
pub fn requests(set: &Map<String, Value>, now: &Map<String, Value>) -> Vec<(&'static str, Value)> {
    let names = |keys: &[&str]| set.get("reset") == Some(&Value::Bool(true)) || keys.iter().any(|key| set.contains_key(*key));
    let mut requests = Vec::new();
    if names(&["viewport"]) {
        requests.push(view(now));
        requests.push(("Emulation.setTouchEmulationEnabled", json!({ "enabled": now.get("viewport").is_some_and(|view| view["touch"] == true) })));
    }
    if names(&["colorScheme", "reducedMotion", "forcedColors", "contrast", "media"]) {
        let features: Vec<Value> = FEATURES.iter().filter_map(|(key, name)| Some(json!({ "name": name, "value": now.get(*key)? }))).collect();
        requests.push(("Emulation.setEmulatedMedia", json!({ "media": now.get("media").unwrap_or(&json!("")), "features": features })));
    }
    if names(&["network"]) {
        // What Chrome's DevTools and Puppeteer use, in ms and bytes a second; fast 3G and slow 4G are the same to both.
        let (offline, latency, down, up) = match now.get("network").and_then(Value::as_str) {
            Some("offline") => (true, 0.0, 0.0, 0.0),
            Some("slow-3g") => (false, 2000.0, 50_000.0, 50_000.0),
            Some("fast-3g" | "slow-4g") => (false, 562.5, 180_000.0, 84_375.0),
            Some("fast-4g") => (false, 165.0, 1_012_500.0, 168_750.0),
            _ => (false, 0.0, -1.0, -1.0),
        };
        requests.push(("Network.emulateNetworkConditions", json!({ "offline": offline, "latency": latency, "downloadThroughput": down, "uploadThroughput": up })));
    }
    if names(&["cpu"]) {
        requests.push(("Emulation.setCPUThrottlingRate", json!({ "rate": now.get("cpu").unwrap_or(&json!(1)) })));
    }
    if names(&["userAgent"]) {
        requests.push(("Emulation.setUserAgentOverride", json!({ "userAgent": now.get("userAgent").unwrap_or(&json!("")) })));
    }
    requests
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn settings_stay_until_they_are_set_again_to_null_or_reset() {
        let none = Map::new();
        let first = merged(&none, &map(json!({ "colorScheme": "dark", "viewport": { "width": 390, "height": 844, "mobile": true, "touch": null }, "cpu": 4 }))).unwrap();
        assert_eq!(Value::Object(first.clone()), json!({ "colorScheme": "dark", "viewport": { "width": 390, "height": 844, "mobile": true, "touch": false }, "cpu": 4 }));
        let second = merged(&first, &map(json!({ "reducedMotion": "reduce", "cpu": null, "media": null }))).unwrap();
        assert_eq!(Value::Object(second.clone()), json!({ "colorScheme": "dark", "reducedMotion": "reduce", "viewport": { "width": 390, "height": 844, "mobile": true, "touch": false } }));
        let third = merged(&second, &map(json!({ "reset": true, "network": "slow-3g" }))).unwrap();
        assert_eq!(Value::Object(third.clone()), json!({ "network": "slow-3g" }), "all of the rest is off first");
        assert_eq!(merged(&third, &map(json!({ "reset": false }))), Ok(third.clone()));
        assert_eq!(merged(&third, &map(json!({ "reset": true }))), Ok(none));
    }

    #[test]
    fn an_error_names_each_key_it_cant_take_and_the_values_in_bounds_are_taken() {
        let refused = |set: Value| merged(&Map::new(), &map(set)).unwrap_err();
        let both = refused(json!({ "darkMode": true, "cpu": 0.5, "colorScheme": "dark" }));
        assert!(both.contains("there is no darkMode") && both.contains("cpu has to be a number from 1 to 20") && !both.contains("colorScheme has"), "{both}");
        for (set, named) in [
            (json!({ "colorScheme": "sepia" }), "colorScheme has to be light, dark"),
            (json!({ "reducedMotion": true }), "reducedMotion"),
            (json!({ "forcedColors": "on" }), "forcedColors"),
            (json!({ "contrast": "high" }), "contrast"),
            (json!({ "media": "tv" }), "media"),
            (json!({ "network": "2g" }), "network has to be offline"),
            (json!({ "cpu": 21 }), "cpu"),
            (json!({ "cpu": "4" }), "cpu"),
            (json!({ "userAgent": "" }), "userAgent"),
            (json!({ "userAgent": "a\nX-Evil: 1" }), "userAgent"),
            (json!({ "userAgent": "a".repeat(501) }), "userAgent"),
            (json!({ "reset": "yes" }), "reset"),
            (json!({ "viewport": 390 }), "viewport has to be"),
            (json!({ "viewport": { "width": 390 } }), "viewport.height"),
            (json!({ "viewport": { "width": 199, "height": 800 } }), "viewport.width"),
            (json!({ "viewport": { "width": 390, "height": 4001 } }), "viewport.height"),
            (json!({ "viewport": { "width": 390.5, "height": 800 } }), "viewport.width"),
            (json!({ "viewport": { "width": 390, "height": 800, "scale": 5 } }), "viewport.scale"),
            (json!({ "viewport": { "width": 390, "height": 800, "mobile": 1 } }), "viewport.mobile"),
            (json!({ "viewport": { "width": 390, "height": 800, "offset": 1 } }), "viewport has no offset"),
        ] {
            let why = refused(set.clone());
            assert!(why.contains(named), "{set}: {why}");
        }
        let edges = json!({ "viewport": { "width": 200, "height": 4000, "scale": 0.5, "touch": true }, "cpu": 20, "userAgent": "a".repeat(500), "contrast": "custom" });
        assert!(merged(&Map::new(), &map(edges)).is_ok());
    }

    #[test]
    fn each_setting_is_the_protocols_request_and_the_media_are_sent_whole() {
        let now = map(json!({ "viewport": { "width": 390, "height": 844, "scale": 3.0, "mobile": true, "touch": true }, "colorScheme": "dark", "contrast": "more", "media": "print", "network": "fast-3g", "cpu": 4, "userAgent": "Test/1" }));
        assert_eq!(
            requests(&map(json!({ "viewport": {}, "userAgent": "Test/1", "cpu": 4, "network": "fast-3g" })), &now),
            [
                ("Emulation.setDeviceMetricsOverride", json!({ "width": 390, "height": 844, "deviceScaleFactor": 3.0, "mobile": true })),
                ("Emulation.setTouchEmulationEnabled", json!({ "enabled": true })),
                ("Network.emulateNetworkConditions", json!({ "offline": false, "latency": 562.5, "downloadThroughput": 180000.0, "uploadThroughput": 84375.0 })),
                ("Emulation.setCPUThrottlingRate", json!({ "rate": 4 })),
                ("Emulation.setUserAgentOverride", json!({ "userAgent": "Test/1" })),
            ]
        );
        // One media setting changed sends the others with it: the call replaces them all.
        let media = json!({ "media": "print", "features": [{ "name": "prefers-color-scheme", "value": "dark" }, { "name": "prefers-contrast", "value": "more" }] });
        assert_eq!(requests(&map(json!({ "contrast": "more" })), &now), [("Emulation.setEmulatedMedia", media)]);
        assert_eq!(requests(&map(json!({ "network": "offline" })), &map(json!({ "network": "offline" })))[0].1["offline"], true);
        assert!(requests(&map(json!({})), &now).is_empty());
        assert_eq!(view(&map(json!({ "viewport": { "width": 390, "height": 844, "mobile": false, "touch": false } }))).1["deviceScaleFactor"], 0);
        assert_eq!(
            requests(&map(json!({ "reset": true })), &Map::new()),
            [
                ("Emulation.clearDeviceMetricsOverride", json!({})),
                ("Emulation.setTouchEmulationEnabled", json!({ "enabled": false })),
                ("Emulation.setEmulatedMedia", json!({ "media": "", "features": [] })),
                ("Network.emulateNetworkConditions", json!({ "offline": false, "latency": 0.0, "downloadThroughput": -1.0, "uploadThroughput": -1.0 })),
                ("Emulation.setCPUThrottlingRate", json!({ "rate": 1 })),
                ("Emulation.setUserAgentOverride", json!({ "userAgent": "" })),
            ]
        );
    }
}
