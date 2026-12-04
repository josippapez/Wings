//! What an `emulate` command has a page take itself to show on: the `set` it was sent as the settings in force, and those
//! as the requests of the DevTools protocol. Chromium keeps them for the page's channel until they are set again, through a
//! navigation to another site, which another process shows, and through a crash (measured in 158), so nothing sends them
//! again as the page moves.
//!
//! A `geolocation` is never the permission granted: Chromium keeps a grant for the site in the profile for good, which the
//! person's own tabs share, so a site an agent was shown a fake place on would later get the person's real one. The page's
//! own `navigator.geolocation` answers the fake place instead (`geolocation_script`), and Chromium's override is set to it
//! too, so nothing real is answered even where that script doesn't reach.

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
const KNOWN: &str = "viewport, colorScheme, reducedMotion, forcedColors, contrast, media, network, cpu, userAgent, geolocation and reset";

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
        ("viewport" | "cpu" | "userAgent" | "geolocation", _) | (_, Some(_)) if value.is_null() => return Ok(None),
        ("viewport", _) => return viewport(value).map(Some),
        ("geolocation", _) => return geolocation(value).map(Some),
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

fn geolocation(value: &Value) -> Result<Value, String> {
    let given = value.as_object().ok_or("geolocation has to be { latitude, longitude, accuracy }, or null")?;
    if let Some(key) = given.keys().find(|key| !["latitude", "longitude", "accuracy"].contains(&key.as_str())) {
        return Err(format!("geolocation has no {key}, only latitude, longitude and accuracy"));
    }
    let number = |key: &str, from: f64, to: f64| given.get(key).and_then(Value::as_f64).filter(|number| (from..=to).contains(number));
    let latitude = number("latitude", -90.0, 90.0).ok_or("geolocation.latitude has to be a number from -90 to 90")?;
    let longitude = number("longitude", -180.0, 180.0).ok_or("geolocation.longitude has to be a number from -180 to 180")?;
    let accuracy = match given.get("accuracy") {
        None | Some(Value::Null) => GEOLOCATION_ACCURACY,
        Some(accuracy) => accuracy.as_f64().filter(|accuracy| *accuracy > 0.0 && *accuracy <= ACCURACY_MOST).ok_or("geolocation.accuracy has to be a number of meters above 0 and up to 100000")?,
    };
    Ok(json!({ "latitude": latitude, "longitude": longitude, "accuracy": accuracy }))
}

/// How many meters a fake place is sure to, when it doesn't say, and the most it may say.
const GEOLOCATION_ACCURACY: f64 = 10.0;
const ACCURACY_MOST: f64 = 100_000.0;

/// What each document of the page runs as it starts, in its own world, for a fake place (`geolocation`): its
/// `navigator.geolocation` answers that place, a moment later as a real one does, and its permission reads as granted,
/// asked of `navigator.permissions` (other permissions are asked of the real one). Only the three numbers come from the
/// command, as JSON numbers: nothing an agent writes is run.
pub fn geolocation_script(place: &Value) -> String {
    let number = |key: &str| serde_json::to_string(&place[key].as_f64().unwrap_or(0.0)).expect("a finite number is JSON");
    let (latitude, longitude, accuracy) = (number("latitude"), number("longitude"), number("accuracy"));
    format!(
        r#"(() => {{
const coords = {{ latitude: {latitude}, longitude: {longitude}, accuracy: {accuracy}, altitude: null, altitudeAccuracy: null, heading: null, speed: null }};
const later = globalThis.setTimeout, stop = globalThis.clearTimeout;
const position = () => {{
  const timestamp = Date.now();
  const shown = {{ ...coords, toJSON() {{ return {{ ...coords }}; }} }};
  return {{ coords: shown, timestamp, toJSON() {{ return {{ coords: {{ ...coords }}, timestamp }}; }} }};
}};
const needs = (name, success) => {{
  if (typeof success !== 'function') throw new TypeError("Failed to execute '" + name + "' on 'Geolocation': parameter 1 is not of type 'Function'.");
}};
const define = (proto, name, value) => Object.defineProperty(proto, name, {{ value, writable: true, enumerable: true, configurable: true }});
if (typeof Geolocation === 'function') {{
  const watches = new Map();
  let next = 0;
  define(Geolocation.prototype, 'getCurrentPosition', function getCurrentPosition(success) {{
    needs('getCurrentPosition', success);
    later.call(globalThis, () => success(position()), 0);
  }});
  define(Geolocation.prototype, 'watchPosition', function watchPosition(success) {{
    needs('watchPosition', success);
    const id = ++next;
    watches.set(id, later.call(globalThis, () => {{ watches.delete(id); success(position()); }}, 0));
    return id;
  }});
  define(Geolocation.prototype, 'clearWatch', function clearWatch(id) {{
    stop.call(globalThis, watches.get(id));
    watches.delete(id);
  }});
}}
if (typeof Permissions === 'function' && typeof Permissions.prototype.query === 'function') {{
  const real = Permissions.prototype.query;
  define(Permissions.prototype, 'query', function query(descriptor) {{
    if (!descriptor || descriptor.name !== 'geolocation') return real.apply(this, arguments);
    const status = new EventTarget();
    Object.defineProperties(status, {{ name: {{ value: 'geolocation', enumerable: true }}, state: {{ value: 'granted', enumerable: true }}, onchange: {{ value: null, writable: true, enumerable: true }} }});
    return Promise.resolve(status);
  }});
}}
}})();"#
    )
}

/// A page in a window drawn at a zoom other than 100% (`ui::zoom`): its size in points, and that zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zoomed {
    pub width: f32,
    pub height: f32,
    pub zoom: f32,
}

impl Zoomed {
    /// A page `width` by `height` points in a window drawn at `zoom`: none at 100%, or for a page of no size.
    pub fn of(width: f32, height: f32, zoom: f32) -> Option<Self> {
        ((zoom - 1.0).abs() > f32::EPSILON && width >= 1.0 && height >= 1.0).then_some(Self { width, height, zoom })
    }
}

/// The request that has the page's view be as the settings in force say, or as it is, at the window's zoom when it has
/// one (`zoomed`). The window's zoom lays the page out as many CSS pixels narrower as it is larger and scales what it
/// draws back up (Blink's root layer transform, which input follows: `DevToolsEmulator::InputEventsScaleForEmulation`),
/// over the zoom Chromium keeps for its site, which stays as the person set it. An agent's viewport is shown as it
/// asked, whatever the window's zoom.
pub fn view(now: &Map<String, Value>, zoomed: Option<Zoomed>) -> (&'static str, Value) {
    match (now.get("viewport"), zoomed) {
        // A scale of 0 is the screen's own.
        (Some(view), _) => (
            "Emulation.setDeviceMetricsOverride",
            json!({ "width": view["width"], "height": view["height"], "deviceScaleFactor": view.get("scale").unwrap_or(&json!(0)), "mobile": view["mobile"] }),
        ),
        (None, Some(Zoomed { width, height, zoom })) => {
            let side = |points: f32| (points / zoom).round().max(1.0) as u32;
            ("Emulation.setDeviceMetricsOverride", json!({ "width": side(width), "height": side(height), "deviceScaleFactor": 0, "mobile": false, "scale": zoom }))
        }
        (None, None) => ("Emulation.clearDeviceMetricsOverride", json!({})),
    }
}

/// The requests that put in force what `set` names of the settings `now`, all of them for a reset. `script` is the
/// identifier of the fake place's script in force (`geolocation_script`), which goes before another comes: a document
/// already open keeps the place it was given until it loads again. `zoomed` is the window's zoom (`view`).
pub fn requests(set: &Map<String, Value>, now: &Map<String, Value>, script: Option<&str>, zoomed: Option<Zoomed>) -> Vec<(&'static str, Value)> {
    let names = |keys: &[&str]| set.get("reset") == Some(&Value::Bool(true)) || keys.iter().any(|key| set.contains_key(*key));
    let mut requests = Vec::new();
    if names(&["viewport"]) {
        requests.push(view(now, zoomed));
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
    if names(&["geolocation"]) {
        if let Some(identifier) = script {
            requests.push(("Page.removeScriptToEvaluateOnNewDocument", json!({ "identifier": identifier })));
        }
        match now.get("geolocation") {
            Some(place) => {
                requests.push(("Emulation.setGeolocationOverride", json!({ "latitude": place["latitude"], "longitude": place["longitude"], "accuracy": place["accuracy"] })));
                // In the page's own world, where its scripts ask, and in the document open now too.
                requests.push(("Page.addScriptToEvaluateOnNewDocument", json!({ "source": geolocation_script(place), "runImmediately": true })));
            }
            None => requests.push(("Emulation.clearGeolocationOverride", json!({}))),
        }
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
            requests(&map(json!({ "viewport": {}, "userAgent": "Test/1", "cpu": 4, "network": "fast-3g" })), &now, None, None),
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
        assert_eq!(requests(&map(json!({ "contrast": "more" })), &now, None, None), [("Emulation.setEmulatedMedia", media)]);
        assert_eq!(requests(&map(json!({ "network": "offline" })), &map(json!({ "network": "offline" })), None, None)[0].1["offline"], true);
        assert!(requests(&map(json!({})), &now, None, None).is_empty());
        assert_eq!(view(&map(json!({ "viewport": { "width": 390, "height": 844, "mobile": false, "touch": false } })), None).1["deviceScaleFactor"], 0);
        assert_eq!(
            requests(&map(json!({ "reset": true })), &Map::new(), Some("7"), None),
            [
                ("Emulation.clearDeviceMetricsOverride", json!({})),
                ("Emulation.setTouchEmulationEnabled", json!({ "enabled": false })),
                ("Emulation.setEmulatedMedia", json!({ "media": "", "features": [] })),
                ("Network.emulateNetworkConditions", json!({ "offline": false, "latency": 0.0, "downloadThroughput": -1.0, "uploadThroughput": -1.0 })),
                ("Emulation.setCPUThrottlingRate", json!({ "rate": 1 })),
                ("Emulation.setUserAgentOverride", json!({ "userAgent": "" })),
                ("Page.removeScriptToEvaluateOnNewDocument", json!({ "identifier": "7" })),
                ("Emulation.clearGeolocationOverride", json!({})),
            ]
        );
    }

    #[test]
    fn a_fake_place_is_three_numbers_in_bounds_until_it_is_null_or_reset() {
        let place = merged(&Map::new(), &map(json!({ "geolocation": { "latitude": 45.815, "longitude": 15.98 } }))).unwrap();
        assert_eq!(Value::Object(place.clone()), json!({ "geolocation": { "latitude": 45.815, "longitude": 15.98, "accuracy": 10.0 } }), "10 meters when it doesn't say");
        let exact = merged(&place, &map(json!({ "geolocation": { "latitude": -90, "longitude": 180, "accuracy": 100000 } }))).unwrap();
        assert_eq!(exact["geolocation"], json!({ "latitude": -90.0, "longitude": 180.0, "accuracy": 100000.0 }));
        assert_eq!(merged(&exact, &map(json!({ "geolocation": null }))), Ok(Map::new()));
        assert_eq!(merged(&exact, &map(json!({ "reset": true }))), Ok(Map::new()));
        assert_eq!(merged(&exact, &map(json!({ "cpu": 2 }))).unwrap()["geolocation"], exact["geolocation"], "it stays while others change");
        for (set, named) in [
            (json!({ "latitude": 90.5, "longitude": 0 }), "geolocation.latitude"),
            (json!({ "latitude": 0, "longitude": -180.1 }), "geolocation.longitude"),
            (json!({ "latitude": "45", "longitude": 0 }), "geolocation.latitude"),
            (json!({ "longitude": 0 }), "geolocation.latitude"),
            (json!({ "latitude": 0, "longitude": 0, "accuracy": 0 }), "geolocation.accuracy"),
            (json!({ "latitude": 0, "longitude": 0, "accuracy": -5 }), "geolocation.accuracy"),
            (json!({ "latitude": 0, "longitude": 0, "accuracy": 100001 }), "geolocation.accuracy"),
            (json!({ "latitude": 0, "longitude": 0, "altitude": 3 }), "geolocation has no altitude"),
            (json!("Zagreb"), "geolocation has to be"),
        ] {
            let why = merged(&Map::new(), &map(json!({ "geolocation": set.clone() }))).unwrap_err();
            assert!(why.contains(named), "{set}: {why}");
        }
    }

    /// A fake place is the page's own script and Chromium's override, never the permission, which Chromium would keep for
    /// the site in the profile the person's own tabs share. Its script goes before the next comes.
    #[test]
    fn a_fake_place_is_a_script_in_the_page_and_the_override_and_goes_before_another_comes() {
        let at = |latitude: f64| map(json!({ "geolocation": { "latitude": latitude, "longitude": 15.98, "accuracy": 25.0 } }));
        let first = requests(&at(45.815), &at(45.815), None, None);
        assert_eq!(first.iter().map(|(method, _)| *method).collect::<Vec<_>>(), ["Emulation.setGeolocationOverride", "Page.addScriptToEvaluateOnNewDocument"]);
        assert_eq!(first[0].1, json!({ "latitude": 45.815, "longitude": 15.98, "accuracy": 25.0 }));
        let script = &first[1].1;
        assert_eq!(script["runImmediately"], true, "the document open now too");
        assert!(script.get("worldName").is_none(), "the page's own world, where its scripts ask");
        assert_eq!(script["source"].as_str(), Some(geolocation_script(&at(45.815)["geolocation"]).as_str()));
        let moved = requests(&at(-33.9), &at(-33.9), Some("3"), None);
        assert_eq!(moved[0], ("Page.removeScriptToEvaluateOnNewDocument", json!({ "identifier": "3" })));
        assert_eq!(moved.iter().map(|(method, _)| *method).collect::<Vec<_>>()[1..], ["Emulation.setGeolocationOverride", "Page.addScriptToEvaluateOnNewDocument"]);
        let gone = requests(&map(json!({ "geolocation": null })), &Map::new(), Some("4"), None);
        assert_eq!(gone, [("Page.removeScriptToEvaluateOnNewDocument", json!({ "identifier": "4" })), ("Emulation.clearGeolocationOverride", json!({}))]);
        assert!(requests(&map(json!({ "cpu": 2 })), &at(1.0), Some("4"), None).iter().all(|(method, _)| !method.contains("Geolocation") && !method.contains("Script")), "only when it is named");
    }

    #[test]
    fn the_fake_places_script_holds_only_its_numbers() {
        let script = geolocation_script(&json!({ "latitude": -33.8688, "longitude": 151.2093, "accuracy": 1e-3 }));
        assert!(script.contains("latitude: -33.8688, longitude: 151.2093, accuracy: 0.001,"), "{script}");
        for answered in ["getCurrentPosition", "watchPosition", "clearWatch", "Permissions.prototype.query", "state: { value: 'granted'"] {
            assert!(script.contains(answered), "{answered}");
        }
        // Nothing but numbers reaches it: a place that isn't one is never written in.
        let odd = geolocation_script(&json!({ "latitude": "1; alert(1)", "longitude": 2, "accuracy": 3 }));
        assert!(odd.contains("latitude: 0.0, longitude: 2.0, accuracy: 3.0,") && !odd.contains("alert"), "{odd}");
    }
}
