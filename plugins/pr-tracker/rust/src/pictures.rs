//! The pictures in an Azure DevOps description or comment. They are attachments that only a signed-in user can download,
//! so the tab gets a short-lived token from the `az` sign-in, keeps it as the secret `azure-devops` (bound to
//! `https://dev.azure.com/`, so Wings sends it nowhere else) and has Wings fetch each picture with it. The text shows at
//! once with the alt text where a picture goes; each picture takes its place when it has been fetched.

use crate::forges::azure;
use serde_json::{Value, json};
use std::{cell::{Cell, RefCell}, collections::HashMap};
use wings_plugin::{host, markdown, task::spawn, ui::{Node, image}};

/// The secret `permissions.secrets` binds to `https://dev.azure.com/`.
const SECRET: &str = "azure-devops";
/// The resource `az` gets Azure DevOps' token for.
const RESOURCE: &str = "499b84ac-1321-427f-aa17-267ca6975798";
/// A token this close to its end is asked for again.
const MARGIN_MS: f64 = 300_000.0;

enum Picture {
    Loading,
    Ready(String),
    Failed,
}

thread_local! {
    static PICTURES: RefCell<HashMap<String, Picture>> = RefCell::new(HashMap::new());
    /// When the token kept as `SECRET` ends, in ms since the epoch.
    static TOKEN_ENDS: Cell<f64> = const { Cell::new(0.0) };
}

/// The picture `src` is, once it has been fetched: for the Markdown's image hook.
pub fn hook(src: &str, alt: &str) -> Option<Node> {
    PICTURES.with(|pictures| match pictures.borrow().get(src) {
        Some(Picture::Ready(id)) => Some(image(id, alt, 560, 420)),
        _ => None,
    })
}

/// The URL Wings may fetch for an address in Markdown, when it is an Azure DevOps attachment (a pull request's or a work
/// item's): its path and query only use what a fetch takes, and it names the API version.
fn attachment_url(src: &str) -> Option<String> {
    let rest = src.strip_prefix("https://dev.azure.com/")?;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let parts: Vec<&str> = path.split('/').collect();
    let plain = |text: &str, extra: &str| text.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.~".contains(&b) || extra.as_bytes().contains(&b));
    let found = parts.iter().position(|part| *part == "_apis").is_some_and(|at| match &parts[at + 1..] {
        ["git", "repositories", _, "pullRequests", _, "attachments", _] | ["wit", "attachments", _] => true,
        _ => false,
    });
    if !found || !plain(path, "/") || parts.iter().any(|part| part.is_empty() || *part == "." || *part == "..") || !plain(query, "=&") {
        return None;
    }
    Some(if query.contains("api-version=") { format!("https://dev.azure.com/{rest}") } else { format!("https://dev.azure.com/{path}?{query}{}api-version=7.1", if query.is_empty() { "" } else { "&" }) })
}

/// Keeps a token for Azure DevOps from `az`, unless the one kept has time left.
async fn token() -> Result<(), String> {
    if host::now() + MARGIN_MS < TOKEN_ENDS.get() {
        return Ok(());
    }
    let args = ["account", "get-access-token", "--resource", RESOURCE, "-o", "json"].map(str::to_owned);
    let out = azure::cli().run(&args, "", true).await.map_err(|error| error.message)?;
    let out: Value = serde_json::from_str(&out).map_err(|error| error.to_string())?;
    host::secret_set(SECRET, out["accessToken"].as_str().ok_or("az gave no token")?).await?;
    TOKEN_ENDS.set(out["expires_on"].as_f64().map_or(0.0, |seconds| seconds * 1000.0));
    Ok(())
}

/// Fetches the picture at `url` and keeps it in Wings under `id`.
async fn fetch(url: &str, id: &str) -> Result<(), String> {
    token().await?;
    let answer = host::call("fetch", json!({ "url": url, "method": "GET", "headers": { "Accept": "image/*" }, "bearer": SECRET, "binary": true })).await?;
    let status = answer["status"].as_u64().unwrap_or(0);
    if !(200..300).contains(&status) {
        return Err(format!("Azure DevOps answered {status}"));
    }
    host::call("registerImage", json!({ "id": id, "data": answer["body"] })).await.map(drop)
}

/// Starts fetching the pictures in these addresses that are Azure DevOps attachments and weren't asked for yet. Each
/// shows on the next draw after it is kept; one that can't be had stays its alt text. Never called from drawing.
pub fn ensure(sources: Vec<String>) {
    let wanted: Vec<(String, String)> = PICTURES.with(|pictures| {
        let mut pictures = pictures.borrow_mut();
        let mut wanted = Vec::new();
        for src in sources {
            if let (false, Some(url)) = (pictures.contains_key(&src), attachment_url(&src)) {
                pictures.insert(src.clone(), Picture::Loading);
                wanted.push((src, url));
            }
        }
        wanted
    });
    if wanted.is_empty() {
        return;
    }
    spawn(async move {
        for (src, url) in wanted {
            let id = format!("az-{:016x}", url.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)));
            let done = if fetch(&url, &id).await.is_ok() { Picture::Ready(id) } else { Picture::Failed };
            PICTURES.with(|pictures| pictures.borrow_mut().insert(src, done));
        }
    });
}

/// Starts fetching the pictures of the Markdown texts of the PR the tab shows.
pub fn ensure_for<'a>(texts: impl IntoIterator<Item = &'a str>) {
    ensure(texts.into_iter().flat_map(markdown::image_sources).collect());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    use wings_plugin::task::block_on;

    #[test]
    fn only_a_pull_request_or_work_item_attachment_on_azure_devops_is_fetched_and_it_names_an_api_version() {
        let pr = "https://dev.azure.com/o/p/_apis/git/repositories/r/pullRequests/1234/attachments/image.png";
        assert_eq!(attachment_url(pr), Some(format!("{pr}?api-version=7.1")));
        let item = "https://dev.azure.com/o/p/_apis/wit/attachments/0a1b?fileName=image.png";
        assert_eq!(attachment_url(item), Some(format!("{item}&api-version=7.1")));
        assert_eq!(attachment_url(&format!("{item}&api-version=7.0")).as_deref(), Some(&*format!("{item}&api-version=7.0")));
        for other in [
            "https://dev.azure.com/o/p/_apis/git/repositories/r/pullRequests/1/threads",
            "https://dev.azure.com/o/p/_apis/wit/attachments/../../x",
            "https://dev.azure.com/o/p/_apis/wit/attachments/a%2Fb",
            "https://dev.azure.com.example.com/o/_apis/wit/attachments/a",
            "https://example.com/o/_apis/wit/attachments/a",
            "http://dev.azure.com/o/_apis/wit/attachments/a",
        ] {
            assert_eq!(attachment_url(other), None, "{other}");
        }
    }

    #[test]
    fn a_picture_is_fetched_with_the_az_token_and_replaces_its_alt_text_once_kept() {
        let seen: std::rc::Rc<RefCell<Vec<String>>> = Rc::default();
        let log = seen.clone();
        host::testing::answer(move |method, params| {
            log.borrow_mut().push(format!("{method} {}", params["args"].as_array().map_or(String::new(), |a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))));
            match method {
                "exec" => Ok(json!({ "code": 0, "stdout": "{\"accessToken\":\"t\",\"expires_on\":99999999999}", "stderr": "" })),
                "fetch" => {
                    assert_eq!(params["bearer"], SECRET);
                    assert_eq!(params["binary"], true);
                    Ok(json!({ "status": 200, "contentType": "image/png", "body": "AAAA" }))
                }
                _ => Ok(Value::Null),
            }
        });
        let src = "https://dev.azure.com/o/p/_apis/git/repositories/r/pullRequests/1234/attachments/image.png";
        assert!(hook(src, "pic").is_none());
        ensure_for([format!("before ![pic]({src}) after").as_str()]);
        block_on(async {});
        let drawn = hook(src, "pic").expect("kept");
        assert!(wings_plugin::ui::tree_json(drawn).to_string().contains("\"Image\""));
        assert!(seen.borrow().iter().any(|call| call.starts_with("exec account get-access-token --resource")), "{:?}", seen.borrow());
        // A second look doesn't fetch again.
        let calls = seen.borrow().len();
        ensure_for([src]);
        ensure_for([format!("![x]({src})").as_str()]);
        block_on(async {});
        assert_eq!(seen.borrow().len(), calls);
    }
}
