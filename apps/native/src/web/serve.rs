//! Local files an agent opens in its Browser tab (`browser__open` with a file's path): Wings serves them over http from a
//! private address, as Chromium runs no ES module and answers no `fetch` of a page opened from `file:`.
//!
//! - Each project gets a server of its own, started the first time one of its agents opens a file, on 127.0.0.1 at a port
//!   the system picks, so each project's pages are an origin of their own. Nothing runs before that, and nothing per frame.
//! - Every address carries the project's token, 32 random bytes made for this run, then the file's real path:
//!   `http://127.0.0.1:<port>/<token>/Users/me/app/report/index.html`. A request without it, or with a Host other than that
//!   address (a rebound DNS name), is answered 404, as is everything refused.
//! - It serves files in the project's folder and in the temporary folders, there by the rules agents' files follow
//!   (`policy`), all checked again where links lead: never a hidden file or folder (a name starting with a dot: `.env`,
//!   `.git`, `.ssh`), never a key or credentials file, and a folder only by its `index.html`, never as a listing.
//! - A page you open from a chat's shared file (`serve_shared`) has a token of its own, and each file under it is answered
//!   with a sandbox (`APART`), so it can't read the project's other files.
//! - Every answer is `no-store`, so a page shows its files as they are now, and carries a content security policy
//!   (`POLICY`): a page's requests, but for scripts and styles, stay on its own address, so a page from a cloned repository
//!   can't quietly send the project's files elsewhere. Scripts and styles still load from any https address (CDNs).

use std::{
    ffi::OsString,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use super::policy;

/// What a page may load: its own files, and from any https address what a local file opened in Chrome may load (scripts,
/// styles, images, fonts, media, frames, fetches), so pages built on CDNs and web fonts work. A remote script could send a
/// file out either way, so the user chose Chrome's behavior. Plugins, a changed `<base>` and forms posting elsewhere stay off.
const POLICY: &str = "default-src 'self' data: blob:; script-src 'self' 'unsafe-inline' 'unsafe-eval' blob: https:; style-src 'self' 'unsafe-inline' https:; img-src 'self' data: blob: https:; media-src 'self' data: blob: https:; font-src 'self' data: blob: https:; frame-src 'self' data: blob: https:; connect-src 'self' data: blob: https:; object-src 'none'; base-uri 'self'; form-action 'self'";

/// Added to `POLICY` for a page opened by a click on a file a chat shared (`serve_shared`): it gets an origin of its own, as
/// a `file:` page has in Chrome, so its scripts can't read the project's other files. It still shows its pictures, styles
/// and scripts. A module, a fetch of its own files and `localStorage` don't work in it.
const APART: &str = "; sandbox allow-scripts allow-forms allow-modals allow-popups allow-downloads";

/// The most bytes of a request's line and headers.
const HEAD_MAX: usize = 16 * 1024;

/// How long a connection may take to send its request: Chromium opens some ahead of need and leaves them idle.
const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// A file served to an agent's tab.
#[derive(Debug, PartialEq)]
pub struct Served {
    /// Where the tab loads it.
    pub url: String,
    /// The file's real path: a folder's `index.html`.
    pub path: PathBuf,
}

/// The folders one project's pages are served from, by their real locations.
struct Roots {
    /// The project's folder: none for one that is the whole disk or the home folder, whose agents get the temporary
    /// folders alone.
    project: Option<PathBuf>,
    temp: Vec<PathBuf>,
}

/// Why a path isn't served.
#[derive(Debug, PartialEq)]
enum Refused {
    Outside,
    Hidden,
    Missing,
    /// A folder with no `index.html`, which is never listed.
    Folder,
    /// The temporary folders' rules refused it (`policy`).
    Temp(String),
}

/// A project's server.
struct Site {
    /// The project's folder as Wings names it, which finds the server again.
    key: PathBuf,
    roots: Roots,
    port: u16,
    token: String,
    /// The token of the pages served `APART`. A page that knows one never learns the other.
    shared: String,
}

/// The servers started this run.
static SITES: Mutex<Vec<Arc<Site>>> = Mutex::new(Vec::new());

/// Serves the local file `asked` (an absolute path or a `file:` address) to an agent of the project whose folder is
/// `project`: where its tab loads it, or why it can't.
pub fn serve(project: &Path, asked: &str) -> Result<Served, String> {
    let (path, rest) = local_path(asked)?;
    site_for(project, &path)?.address(&path, &rest, false)
}

/// `serve` for the web page `file` a chat shared and you opened: nobody chose to let it read the project, so it is served
/// `APART`.
pub fn serve_shared(project: &Path, file: &Path) -> Result<Served, String> {
    site_for(project, file)?.address(file, "", true)
}

/// The server of `project`, started when it has none and may serve `path`.
fn site_for(project: &Path, path: &Path) -> Result<Arc<Site>, String> {
    let mut sites = SITES.lock().unwrap();
    if let Some(site) = sites.iter().find(|site| site.key == project) {
        return Ok(site.clone());
    }
    let roots = Roots { project: project_root(project), temp: policy::Files::temp().listed().to_vec() };
    // Checked before a server starts, so a refused file starts none.
    roots.resolve(path).map_err(|refused| roots.words(path, refused))?;
    let site = Site::start(project.to_path_buf(), roots).map_err(|error| format!("Wings couldn't serve local files: {error}"))?;
    sites.push(site.clone());
    Ok(site)
}

/// The path `asked` names, and what follows it in a `file:` address (`?query#fragment`), which the served address keeps.
fn local_path(asked: &str) -> Result<(PathBuf, String), String> {
    let asked = asked.trim();
    if !asked.get(..5).is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:")) {
        return match asked.starts_with('/') {
            true => Ok((PathBuf::from(asked), String::new())),
            false => Err(format!("{asked} isn't a full path or a file: address")),
        };
    }
    let rest = &asked[5..];
    let rest = rest.strip_prefix("//localhost").or_else(|| rest.strip_prefix("//")).unwrap_or(rest);
    if !rest.starts_with('/') {
        return Err(format!("{asked} isn't a file on this Mac"));
    }
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let bytes = decode(&rest[..end]).ok_or_else(|| format!("{asked} isn't a valid file: address"))?;
    Ok((PathBuf::from(OsString::from_vec(bytes)), rest[end..].to_owned()))
}

/// The real location of the project's folder, unless that is the whole disk or the home folder, which agents are never
/// served whole.
fn project_root(project: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(project).ok()?;
    let home = std::env::var_os("HOME").and_then(|home| std::fs::canonicalize(home).ok());
    (real != Path::new("/") && home.as_ref() != Some(&real)).then_some(real)
}

impl Roots {
    /// The root `path` is in, the innermost when one is inside another, and whether it is a temporary folder.
    fn root_of(&self, path: &Path) -> Option<(&Path, bool)> {
        let project = self.project.iter().map(|root| (root.as_path(), false));
        let temp = self.temp.iter().map(|root| (root.as_path(), true));
        project.chain(temp).filter(|(root, _)| path.starts_with(root)).max_by_key(|(root, _)| root.as_os_str().len())
    }

    /// `path` checked as written, when it is written inside a root (`/tmp` is written outside its real `/private/tmp`), and
    /// where its links lead: inside a root, and nothing below the root hidden or a secret. Its real location.
    fn check(&self, path: &Path) -> Result<PathBuf, Refused> {
        if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
            return Err(Refused::Outside);
        }
        if self.root_of(path).is_some() {
            self.plain(path)?;
        }
        let real = std::fs::canonicalize(path).map_err(|_| Refused::Missing)?;
        self.plain(&real)?;
        Ok(real)
    }

    fn plain(&self, path: &Path) -> Result<(), Refused> {
        let (root, _) = self.root_of(path).ok_or(Refused::Outside)?;
        let below = path.strip_prefix(root).map_err(|_| Refused::Outside)?;
        let names: Vec<&[u8]> = below.components().map(|part| part.as_os_str().as_bytes()).collect();
        if names.iter().any(|name| name.starts_with(b".")) || names.last().is_some_and(|name| secret(name)) {
            return Err(Refused::Hidden);
        }
        Ok(())
    }

    /// The file `path` names, a folder's `index.html`, by its real location, or why it isn't served.
    fn resolve(&self, path: &Path) -> Result<PathBuf, Refused> {
        let mut real = self.check(path)?;
        if real.is_dir() {
            real = self.check(&real.join("index.html")).map_err(|refused| if refused == Refused::Missing { Refused::Folder } else { refused })?;
        }
        if !real.is_file() {
            return Err(Refused::Missing);
        }
        // A temporary folder holds other apps' and users' files too: only this user's, nobody else can write, in a
        // folder of their own, as for the files agents name there.
        if self.root_of(&real).is_some_and(|(_, temp)| temp) {
            policy::Files::of_roots(self.temp.clone()).input(&real.to_string_lossy(), "").map_err(Refused::Temp)?;
        }
        Ok(real)
    }

    /// What the agent is told of a refusal.
    fn words(&self, path: &Path, refused: Refused) -> String {
        let shown = path.display();
        match refused {
            Refused::Outside => {
                let temp: Vec<String> = self.temp.iter().map(|root| root.display().to_string()).collect();
                let project = match &self.project {
                    Some(project) => format!("this project's folder ({}) and ", project.display()),
                    None => String::new(),
                };
                format!("{shown} is outside the folders Wings opens local files from: {project}the temporary folders ({}).", temp.join(", "))
            }
            Refused::Hidden => format!("Wings doesn't open hidden files or folders (a name starting with a dot, like .env or .git) or key and credentials files: {shown}"),
            Refused::Missing => format!("{shown} doesn't exist."),
            Refused::Folder => format!("{shown} is a folder without an index.html: open a file in it."),
            Refused::Temp(why) => why,
        }
    }
}

/// Whether a file's name is a key's or credentials': its contents are never a page's to read.
fn secret(name: &[u8]) -> bool {
    let name = String::from_utf8_lossy(name).to_ascii_lowercase();
    let extension = name.rsplit_once('.').map(|(_, extension)| extension);
    ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"].iter().any(|start| name.starts_with(start))
        || (name.starts_with("credentials") && matches!(extension, None | Some("json")))
        || extension.is_some_and(|extension| ["pem", "key", "p12", "pfx", "keystore", "jks", "kdbx", "ppk", "env"].contains(&extension))
        || ["npmrc", "netrc", "pgpass", "htpasswd"].contains(&name.as_str())
}

impl Site {
    fn start(key: PathBuf, roots: Roots) -> std::io::Result<Arc<Self>> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let site = Arc::new(Self { key, roots, port: listener.local_addr()?.port(), token: token()?, shared: token()? });
        let serving = site.clone();
        std::thread::Builder::new().name("local-files".into()).spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let site = serving.clone();
                let _ = std::thread::Builder::new().name("local-file".into()).spawn(move || site.answer(stream));
            }
        })?;
        Ok(site)
    }

    /// The address of `path`, with `rest` after it, served `apart` or not.
    fn address(&self, path: &Path, rest: &str, apart: bool) -> Result<Served, String> {
        let file = self.roots.resolve(path).map_err(|refused| self.roots.words(path, refused))?;
        let token = if apart { &self.shared } else { &self.token };
        Ok(Served { url: format!("http://127.0.0.1:{}/{token}{}{rest}", self.port, encode(file.as_os_str().as_bytes())), path: file })
    }

    fn answer(&self, mut stream: TcpStream) {
        let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
        let Some(head) = read_head(&mut stream) else { return };
        let reply = self.respond(&head);
        let _ = reply.write(&mut stream, head.starts_with("HEAD "));
    }

    /// The answer to a request's line and headers.
    fn respond(&self, head: &str) -> Reply {
        let mut lines = head.split("\r\n");
        let mut request = lines.next().unwrap_or_default().split(' ');
        let (Some(method), Some(target), Some(version), None) = (request.next(), request.next(), request.next(), request.next()) else {
            return Reply::status(400);
        };
        if !version.starts_with("HTTP/1.") {
            return Reply::status(400);
        }
        if method != "GET" && method != "HEAD" {
            return Reply::status(405);
        }
        let hosts: Vec<&str> = lines.filter_map(|line| line.split_once(':')).filter(|(name, _)| name.trim().eq_ignore_ascii_case("host")).map(|(_, value)| value.trim()).collect();
        if hosts != [format!("127.0.0.1:{}", self.port)] {
            return Reply::status(404);
        }
        let path = target.split('?').next().unwrap_or_default();
        let Some((token, file)) = path.strip_prefix('/').and_then(|path| path.split_once('/')) else { return Reply::status(404) };
        let apart = same(token.as_bytes(), self.shared.as_bytes());
        if !apart && !same(token.as_bytes(), self.token.as_bytes()) {
            return Reply::status(404);
        }
        // Decoded before it is checked, so `%2e%2e` is a `..` like any other, and never a name of its own.
        let Some(bytes) = decode(file) else { return Reply::status(404) };
        if bytes.contains(&0) || bytes.split(|byte| *byte == b'/').any(|part| part == b"." || part == b"..") {
            return Reply::status(404);
        }
        let mut wanted = b"/".to_vec();
        wanted.extend(bytes);
        let wanted = PathBuf::from(OsString::from_vec(wanted));
        // A folder's own address ends with a slash, so its page's relative addresses are of its files.
        if !path.ends_with('/') && self.roots.check(&wanted).is_ok_and(|real| real.is_dir()) && self.roots.resolve(&wanted).is_ok() {
            return Reply { status: 301, location: Some(format!("{path}/")), ..Reply::status(301) };
        }
        let Ok(real) = self.roots.resolve(&wanted) else { return Reply::status(404) };
        match std::fs::File::open(&real) {
            Ok(file) => Reply { status: 200, kind: kind(&real), file: Some(file), location: None, apart },
            Err(_) => Reply::status(404),
        }
    }
}

/// An answer: its status, and a file's contents or a word of its own.
struct Reply {
    status: u16,
    kind: &'static str,
    file: Option<std::fs::File>,
    location: Option<String>,
    apart: bool,
}

impl Reply {
    fn status(status: u16) -> Self {
        Self { status, kind: "text/plain; charset=utf-8", file: None, location: None, apart: false }
    }

    fn write(self, stream: &mut TcpStream, head_only: bool) -> std::io::Result<()> {
        let (reason, word) = match self.status {
            200 => ("OK", ""),
            301 => ("Moved Permanently", ""),
            400 => ("Bad Request", "Bad request"),
            405 => ("Method Not Allowed", "Method not allowed"),
            _ => ("Not Found", "Not found"),
        };
        let length = match &self.file {
            Some(file) => file.metadata()?.len(),
            None => word.len() as u64,
        };
        let mut head = format!(
            "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {length}\r\nCache-Control: no-store\r\nContent-Security-Policy: {POLICY}{}\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n",
            self.status,
            self.kind,
            if self.apart { APART } else { "" }
        );
        if let Some(location) = &self.location {
            head += &format!("Location: {location}\r\n");
        }
        head += "\r\n";
        stream.write_all(head.as_bytes())?;
        if !head_only {
            match self.file {
                Some(file) => {
                    std::io::copy(&mut file.take(length), stream)?;
                }
                None => stream.write_all(word.as_bytes())?,
            }
        }
        stream.flush()
    }
}

/// A request's line and headers, up to the blank line, or none for one too long, cut short or not text.
fn read_head(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 4096];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = stream.read(&mut chunk).ok().filter(|read| *read > 0)?;
        head.extend_from_slice(&chunk[..read]);
        if head.len() > HEAD_MAX {
            return None;
        }
    }
    String::from_utf8(head).ok()
}

/// What a file is, by its extension: text in UTF-8, and anything unknown as bytes to download.
fn kind(path: &Path) -> &'static str {
    let extension = path.extension().map(|extension| extension.to_string_lossy().to_ascii_lowercase());
    match extension.as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs" | "cjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json" | "map") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("wasm") => "application/wasm",
        Some("pdf") => "application/pdf",
        Some("xml") => "application/xml",
        Some("txt" | "md" | "csv") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// 32 random bytes as 64 lowercase hex digits.
fn token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Whether two tokens are the same, in a time that doesn't say how much of one matched.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |differ, (a, b)| differ | (a ^ b)) == 0
}

/// `%XX` decoded, or none for a `%` that isn't followed by two hex digits.
fn decode(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        if byte == b'%' {
            let hex = std::str::from_utf8(after.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &after[2..];
        } else {
            bytes.push(byte);
            rest = after;
        }
    }
    Some(bytes)
}

/// A path as an address's path: every byte but the unreserved characters of RFC 3986 and `/` as `%XX`.
fn encode(path: &[u8]) -> String {
    let mut out = String::with_capacity(path.len());
    for &byte in path {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests;
