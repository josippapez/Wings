use std::{
    io::{Read, Write},
    net::TcpStream,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

use super::*;

static COUNT: AtomicU32 = AtomicU32::new(0);

/// A new folder of its own under the system's temporary folder, by its real location, owned and private.
fn folder(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("wings-serve-{}-{}-{name}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::canonicalize(path).unwrap()
}

/// A file (its folders as needed), private as the temporary folders' rules ask.
fn write(root: &Path, name: &str, text: &str) -> PathBuf {
    let path = root.join(name);
    let mut made = path.parent().unwrap().to_path_buf();
    let mut new = Vec::new();
    while made != root {
        new.push(made.clone());
        made.pop();
    }
    for dir in new.iter().rev() {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    path
}

fn site(project: &Path, temp: &[&Path]) -> Arc<Site> {
    let roots = Roots { project: Some(project.to_path_buf()), temp: temp.iter().map(|path| path.to_path_buf()).collect() };
    Site::start(project.to_path_buf(), roots).unwrap()
}

struct Answer {
    status: u16,
    head: String,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().find_map(|line| line.split_once(':').filter(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.trim()))
    }
}

/// A raw request to `port`, with the Host header as given (none for `None`).
fn raw(port: u16, target: &str, host: Option<&str>) -> Answer {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let host = host.map(|host| format!("Host: {host}\r\n")).unwrap_or_default();
    stream.write_all(format!("GET {target} HTTP/1.1\r\n{host}Connection: close\r\n\r\n").as_bytes()).unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    Answer { status: head.split(' ').nth(1).and_then(|status| status.parse().ok()).unwrap(), head: head.to_owned(), body: body.to_owned() }
}

/// `path` (a real file path) asked of `site` as its pages do.
fn get(site: &Site, path: &Path) -> Answer {
    raw(site.port, &format!("/{}{}", site.token, encode(path.as_os_str().as_bytes())), Some(&format!("127.0.0.1:{}", site.port)))
}

fn status(site: &Site, path: &Path) -> u16 {
    get(site, path).status
}

#[test]
fn a_page_its_module_and_its_data_are_served_with_their_types_and_never_cached() {
    let project = folder("app");
    let page = write(&project, "report/index.html", "<script type=module src=\"./app.mjs\"></script>");
    let module = write(&project, "report/app.mjs", "import { x } from './lib/x.js'; fetch('data/rows.json');");
    write(&project, "report/lib/x.js", "export const x = 1;");
    write(&project, "report/data/rows.json", "[1]");
    write(&project, "report/style.css", "a{}");
    write(&project, "report/logo.svg", "<svg/>");
    write(&project, "report/font.woff2", "w");
    write(&project, "report/m.wasm", "w");
    write(&project, "report/notes.md", "# hi");
    let site = site(&project, &[]);
    let answer = get(&site, &page);
    assert_eq!((answer.status, answer.body.as_str()), (200, "<script type=module src=\"./app.mjs\"></script>"));
    assert_eq!(answer.header("content-type"), Some("text/html; charset=utf-8"));
    assert_eq!(answer.header("cache-control"), Some("no-store"));
    let policy = answer.header("content-security-policy").unwrap().to_owned();
    for part in ["default-src 'self' data: blob:", "img-src 'self' data: blob: https:", "media-src 'self' data: blob: https:", "font-src 'self' data: blob: https:", "frame-src 'self' data: blob: https:", "connect-src 'self' data: blob: https:", "object-src 'none'", "base-uri 'self'", "form-action 'self'"] {
        assert!(policy.split("; ").any(|directive| directive == part), "{part} in {policy}");
    }
    // Scripts and styles load from CDNs, as a local file in Chrome does.
    assert!(policy.split("; ").any(|d| d.starts_with("script-src ") && d.contains("https:")) && policy.split("; ").any(|d| d.starts_with("style-src ") && d.contains("https:")));
    // Refusals carry it too.
    assert_eq!(raw(site.port, "/nope", Some(&format!("127.0.0.1:{}", site.port))).header("content-security-policy"), Some(policy.as_str()));
    assert_eq!(get(&site, &module).header("content-type"), Some("text/javascript; charset=utf-8"));
    assert_eq!(get(&site, &project.join("report/lib/x.js")).header("content-type"), Some("text/javascript; charset=utf-8"));
    assert_eq!(get(&site, &project.join("report/data/rows.json")).header("content-type"), Some("application/json"));
    for (name, kind) in [("style.css", "text/css; charset=utf-8"), ("logo.svg", "image/svg+xml"), ("font.woff2", "font/woff2"), ("m.wasm", "application/wasm"), ("notes.md", "text/plain; charset=utf-8")] {
        assert_eq!(get(&site, &project.join("report").join(name)).header("content-type"), Some(kind), "{name}");
    }
}

#[test]
fn a_folder_is_served_by_its_index_after_a_redirect_to_its_slash_and_never_as_a_listing() {
    let project = folder("folders");
    write(&project, "site/index.html", "home");
    write(&project, "bare/notes.txt", "n");
    let site = site(&project, &[]);
    let bare = format!("/{}{}", site.token, encode(project.join("site").as_os_str().as_bytes()));
    let host = format!("127.0.0.1:{}", site.port);
    let moved = raw(site.port, &bare, Some(&host));
    assert_eq!((moved.status, moved.header("location")), (301, Some(format!("{bare}/").as_str())));
    let home = raw(site.port, &format!("{bare}/"), Some(&host));
    assert_eq!((home.status, home.body.as_str()), (200, "home"));
    // No index.html: not found, with or without the slash, and never a list of its files.
    let folder = format!("/{}{}", site.token, encode(project.join("bare").as_os_str().as_bytes()));
    for target in [folder.clone(), format!("{folder}/")] {
        let answer = raw(site.port, &target, Some(&host));
        assert_eq!(answer.status, 404, "{target}");
        assert!(!answer.body.contains("notes.txt"));
    }
}

#[test]
fn a_request_without_the_projects_token_or_with_another_host_is_not_found() {
    let project = folder("gate");
    let file = write(&project, "a.txt", "secret");
    let site = site(&project, &[]);
    let host = format!("127.0.0.1:{}", site.port);
    let path = encode(file.as_os_str().as_bytes());
    assert_eq!(raw(site.port, &format!("/{}{path}", site.token), Some(&host)).status, 200);
    for target in [path.clone(), format!("/{}{path}", "0".repeat(64)), format!("/{}{path}", &site.token[..63]), format!("/{}x{path}", site.token), format!("/{}", site.token)] {
        assert_eq!(raw(site.port, &target, Some(&host)).status, 404, "{target}");
    }
    let good = format!("/{}{path}", site.token);
    // A rebound DNS name, another port, no Host and two Hosts all fail.
    for wrong in [Some("evil.example.com"), Some("evil.example.com:80"), Some("localhost"), Some(&format!("localhost:{}", site.port)[..]), Some("127.0.0.1"), Some("127.0.0.1:1"), None] {
        let answer = raw(site.port, &good, wrong);
        assert_eq!(answer.status, 404, "{wrong:?}");
        assert!(!answer.body.contains("secret"));
    }
    let mut stream = TcpStream::connect(("127.0.0.1", site.port)).unwrap();
    stream.write_all(format!("GET {good} HTTP/1.1\r\nHost: {host}\r\nHost: evil.example.com\r\n\r\n").as_bytes()).unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    assert!(text.starts_with("HTTP/1.1 404"), "{text}");
    // Only GET and HEAD.
    let mut stream = TcpStream::connect(("127.0.0.1", site.port)).unwrap();
    stream.write_all(format!("POST {good} HTTP/1.1\r\nHost: {host}\r\nContent-Length: 0\r\n\r\n").as_bytes()).unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    assert!(text.starts_with("HTTP/1.1 405"), "{text}");
}

#[test]
fn traversal_plain_or_percent_encoded_never_leaves_the_folder() {
    let outer = folder("traversal");
    let project = outer.join("project");
    std::fs::create_dir(&project).unwrap();
    write(&project, "ok.txt", "ok");
    write(&outer, "outside.txt", "outside");
    let site = site(&project, &[]);
    let host = format!("127.0.0.1:{}", site.port);
    let base = format!("/{}", site.token);
    let outside = outer.join("outside.txt");
    assert_eq!(status(&site, &outside), 404);
    let inside = project.to_string_lossy().trim_start_matches('/').to_owned();
    for tail in [
        format!("{inside}/../outside.txt"),
        format!("{inside}/%2e%2e/outside.txt"),
        format!("{inside}/%2E%2E/outside.txt"),
        format!("{inside}/..%2foutside.txt"),
        format!("{inside}/%2e%2e%2foutside.txt"),
        format!("{inside}/./ok.txt"),
        format!("{inside}/%2e/ok.txt"),
        format!("{inside}/ok.txt%00.html"),
        format!("{inside}/%zz"),
    ] {
        let answer = raw(site.port, &format!("{base}/{tail}"), Some(&host));
        assert_eq!(answer.status, 404, "{tail}");
        assert!(!answer.body.contains("outside"), "{tail}");
    }
    assert_eq!(raw(site.port, &format!("{base}/{inside}/ok.txt"), Some(&host)).status, 200);
}

#[test]
fn a_link_that_leads_out_of_the_folder_is_not_followed_and_one_inside_is() {
    let outer = folder("links");
    let project = outer.join("project");
    std::fs::create_dir(&project).unwrap();
    write(&project, "real.txt", "real");
    write(&outer, "outside.txt", "outside");
    write(&outer, "other/secret.txt", "other");
    symlink(outer.join("outside.txt"), project.join("leak.txt")).unwrap();
    symlink(outer.join("other"), project.join("leakdir")).unwrap();
    symlink(project.join("real.txt"), project.join("alias.txt")).unwrap();
    // A link into a hidden folder of its own project.
    write(&project, ".git/config", "token");
    symlink(project.join(".git/config"), project.join("config.txt")).unwrap();
    let site = site(&project, &[]);
    assert_eq!(status(&site, &project.join("leak.txt")), 404);
    assert_eq!(status(&site, &project.join("leakdir/secret.txt")), 404);
    assert_eq!(status(&site, &project.join("config.txt")), 404);
    assert_eq!(get(&site, &project.join("alias.txt")).body, "real");
}

#[test]
fn hidden_files_and_folders_at_any_depth_and_secret_names_are_not_found() {
    let project = folder("hidden");
    write(&project, "index.html", "hi");
    let hidden = [".env", ".git/config", ".ssh/id_ed25519", "a/.aws/credentials", "a/b/c/.hidden.html", ".well-known/x.txt", "deep/.cache/ok.js"];
    let secrets = ["server.pem", "a/tls.key", "id_rsa", "id_rsa.pub", "a/id_ed25519", "credentials.json", "Credentials", "bundle.p12", "cert.pfx", "prod.env", "npmrc", "a/b/kube.keystore"];
    for name in hidden.iter().chain(&secrets) {
        write(&project, name, "private");
    }
    write(&project, "env.js", "fine");
    write(&project, "credentials-help.html", "fine");
    let site = site(&project, &[]);
    for name in hidden.iter().chain(&secrets) {
        let answer = get(&site, &project.join(name));
        assert_eq!(answer.status, 404, "{name}");
        assert!(!answer.body.contains("private"), "{name}");
    }
    // The names are matched, not their look-alikes.
    assert_eq!(status(&site, &project.join("env.js")), 200);
    assert_eq!(status(&site, &project.join("credentials-help.html")), 200);
    assert_eq!(status(&site, &project.join("index.html")), 200);
}

#[test]
fn a_projects_token_and_roots_never_reach_another_projects_files() {
    let a = folder("proj-a");
    let b = folder("proj-b");
    write(&a, "a.txt", "of a");
    write(&b, "b.txt", "of b");
    let (site_a, site_b) = (site(&a, &[]), site(&b, &[]));
    assert_ne!((site_a.port, &site_a.token), (site_b.port, &site_b.token));
    assert_eq!(get(&site_a, &a.join("a.txt")).body, "of a");
    // Its own token, another's files.
    assert_eq!(status(&site_a, &b.join("b.txt")), 404);
    assert_eq!(status(&site_b, &a.join("a.txt")), 404);
    // Another's token on its own port or the other's port.
    let host_a = format!("127.0.0.1:{}", site_a.port);
    let path = encode(a.join("a.txt").as_os_str().as_bytes());
    assert_eq!(raw(site_a.port, &format!("/{}{path}", site_b.token), Some(&host_a)).status, 404);
    assert_eq!(raw(site_b.port, &format!("/{}{path}", site_a.token), Some(&format!("127.0.0.1:{}", site_b.port))).status, 404);
}

#[test]
fn a_temporary_folder_is_served_only_for_files_the_rules_of_agents_files_accept() {
    let project = folder("with-temp");
    let temp = folder("temp-root");
    write(&temp, "board/index.html", "board");
    let loose = write(&temp, "board/loose.html", "loose");
    std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o666)).unwrap();
    write(&temp, "board/.env", "private");
    let site = site(&project, &[&temp]);
    assert_eq!(get(&site, &temp.join("board/index.html")).body, "board");
    // Writable by others, hidden, or outside every root.
    assert_eq!(status(&site, &temp.join("board/loose.html")), 404);
    assert_eq!(status(&site, &temp.join("board/.env")), 404);
    assert_eq!(status(&site, Path::new("/etc/hosts")), 404);
}

#[test]
fn serve_gives_the_address_of_a_file_asked_as_a_path_or_a_file_address() {
    let project = folder("serve-ok");
    let page = write(&project, "my report/index.html", "hi");
    let served = serve(&project, &page.to_string_lossy()).unwrap();
    assert_eq!(served.path, page);
    let (origin, rest) = served.url.split_once("/").map(|(scheme, rest)| (scheme, rest)).unwrap();
    assert_eq!(origin, "http:");
    let rest = rest.trim_start_matches('/');
    let (host, path) = rest.split_once('/').unwrap();
    assert!(host.starts_with("127.0.0.1:"), "{host}");
    let (token, file) = path.split_once('/').unwrap();
    assert_eq!(token.len(), 64);
    assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert!(file.ends_with("/my%20report/index.html"), "{file}");
    // The same project is served by the same server, a file address and a folder as well, and a query is kept.
    let by_url = serve(&project, &format!("file://{}?x=1#top", encode(page.as_os_str().as_bytes()))).unwrap();
    assert_eq!(by_url.url, format!("{}?x=1#top", served.url));
    let by_folder = serve(&project, &page.parent().unwrap().to_string_lossy()).unwrap();
    assert_eq!(by_folder.url, served.url);
    let localhost = serve(&project, &format!("file://localhost{}", encode(page.as_os_str().as_bytes()))).unwrap();
    assert_eq!(localhost.url, served.url);
    // And what it gave opens.
    let (port, token) = (host.rsplit_once(':').unwrap().1.parse::<u16>().unwrap(), token);
    let answer = raw(port, &format!("/{token}{}", &path[64..]), Some(host));
    assert_eq!((answer.status, answer.body.as_str()), (200, "hi"));
}

#[test]
fn serve_refuses_outside_hidden_missing_and_listing_with_words_that_name_the_folders() {
    let project = folder("serve-no");
    write(&project, ".env", "k");
    write(&project, "bare/x.txt", "x");
    write(&project, "id_rsa", "k");
    let outside = serve(&project, "/etc/hosts").unwrap_err();
    assert!(outside.contains("outside the folders") && outside.contains(&project.display().to_string()) && outside.contains("temporary folders"), "{outside}");
    assert!(serve(&project, "file:///etc/hosts").unwrap_err().contains("outside the folders"));
    assert!(serve(&project, &format!("{}/../../etc/hosts", project.display())).unwrap_err().contains("outside the folders"));
    assert!(serve(&project, &project.join(".env").to_string_lossy()).unwrap_err().contains("hidden"));
    assert!(serve(&project, &project.join("id_rsa").to_string_lossy()).unwrap_err().contains("hidden"));
    assert!(serve(&project, &project.join("none.html").to_string_lossy()).unwrap_err().contains("doesn't exist"));
    assert!(serve(&project, &project.join("bare").to_string_lossy()).unwrap_err().contains("without an index.html"));
    for odd in ["relative/path.html", "", "file:relative", "file:///a/%zz"] {
        assert!(serve(&project, odd).is_err(), "{odd}");
    }
    // A link out of the project.
    symlink("/etc/hosts", project.join("hosts.txt")).unwrap();
    assert!(serve(&project, &project.join("hosts.txt").to_string_lossy()).unwrap_err().contains("outside the folders"));
    // A refusal starts no server.
    assert!(SITES.lock().unwrap().iter().all(|site| site.key != project));
}

#[test]
fn a_project_that_is_the_whole_disk_or_the_home_folder_gets_the_temporary_folders_alone() {
    assert_eq!(project_root(Path::new("/")), None);
    if let Some(home) = std::env::var_os("HOME") {
        assert_eq!(project_root(Path::new(&home)), None);
    }
    let project = folder("a-real-project");
    assert_eq!(project_root(&project), Some(project));
}

#[test]
fn a_file_address_decodes_to_the_path_it_names() {
    assert_eq!(local_path("file:///a/b%20c.html?x=1#y").unwrap(), (PathBuf::from("/a/b c.html"), "?x=1#y".into()));
    assert_eq!(local_path("FILE:///a").unwrap().0, PathBuf::from("/a"));
    assert_eq!(local_path("/a/b").unwrap(), (PathBuf::from("/a/b"), String::new()));
    assert!(local_path("file://host/a").is_err());
    assert!(local_path("a/b").is_err());
    assert!(local_path("file:///a/%2").is_err());
}

/// A page Claude shared could read the project's other files and send them away.
#[test]
fn a_shared_page_and_what_it_loads_get_a_sandbox_and_a_token_of_their_own() {
    let project = folder("shared");
    let page = write(&project, "report/index.html", "<p>Hi</p>");
    let own = serve_shared(&project, &page).unwrap();
    let agents = serve(&project, &page.to_string_lossy()).unwrap();
    let host = own.url.strip_prefix("http://").unwrap().split('/').next().unwrap().to_owned();
    let port = host.rsplit(':').next().unwrap().parse().unwrap();
    let policy = |url: &str| {
        let answer = raw(port, url.strip_prefix(&format!("http://{host}")).unwrap(), Some(&host));
        assert_eq!(answer.status, 200, "{url}");
        answer.header("content-security-policy").unwrap().to_owned()
    };
    let sandbox = policy(&own.url);
    assert!(sandbox.contains("; sandbox allow-scripts") && !sandbox.contains("allow-same-origin") && !sandbox.contains("allow-top"), "{sandbox}");
    // Every page under its token is, so one can't open another without the sandbox.
    let folder = own.url.strip_suffix("index.html").unwrap();
    assert!(policy(folder).contains("; sandbox"));
    assert!(!policy(&agents.url).contains("sandbox"));
    let token = |url: &str| url.split('/').nth(3).unwrap().to_owned();
    assert_ne!(token(&own.url), token(&agents.url));
}
