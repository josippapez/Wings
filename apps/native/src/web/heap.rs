//! Memory snapshots of a Chromium page (`memory`): saved as they come, and read for what takes the memory, what grew between
//! two, and what keeps an object alive.
//!
//! V8 takes a snapshot of everything its process holds, not of the page alone: a page of the same site in another tab, one
//! kept to come back to, an extension's content script, with every text in them, a typed password too. So no text is kept.
//! The file is written as Chromium's chunks come, with its table of strings made anew: only class names and the names of
//! properties and variables that read as code (`class_name`, `is_key`) are in it, every other string is empty, and it is
//! never on the disk otherwise. What is told of a file, one of another tool's too, is made of those names, counts and sizes.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fmt,
    fs::File,
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Mutex, mpsc},
};

use serde::{
    Deserialize,
    de::{DeserializeSeed, Deserializer, Error as _, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Value, json};

use super::policy::{self, Files};

/// The most bytes of a snapshot that is taken or read.
pub const LARGEST: u64 = 1024 * 1024 * 1024;
/// The snapshots with no path of an agent's that are kept.
pub const KEPT: usize = 5;
/// The classes a summary or a comparison names.
const CLASSES: usize = 30;
/// The steps told of the path to an object.
const STEPS: usize = 40;
/// The most characters of a class's name, and of a property's.
const CLASS_MAX: usize = 100;
const KEY_MAX: usize = 50;

const TOO_LARGE: &str = "The memory snapshot is larger than 1 GB";
/// Never with what the JSON parser says, which quotes what it found: a text of the page.
const NOT_ONE: &str = "That isn't a memory snapshot as Chromium writes it (.heapsnapshot)";

/// A class's name as code has it, or none: a constructor's or a C++ class's, without what it is a class of (`Vector<int>`,
/// `Window / https://...`), the tag alone of an element (`<a href="...">` has its attributes in the snapshot), and V8's own
/// names in parentheses.
fn class_name(raw: &str) -> Option<String> {
    let (detached, name) = raw.strip_prefix("Detached ").map_or(("", raw), |name| ("Detached ", name));
    let code = |text: &str| -> String {
        let name: String = text.chars().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | ':')).collect();
        let rest = &text[name.len()..];
        if rest.is_empty() || rest.starts_with('<') || rest.starts_with(" / ") { name } else { String::new() }
    };
    let kept = if let Some(tag) = name.strip_prefix('<') {
        let tag: String = tag.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        if tag.is_empty() { String::new() } else { format!("<{tag}>") }
    } else if let Some(of_v8) = name.strip_prefix("system / ") {
        Some(code(of_v8)).filter(|name| !name.is_empty()).map(|name| format!("system / {name}")).unwrap_or_default()
    } else if let Some(root) = name.strip_prefix('(').and_then(|name| name.strip_suffix(')')) {
        if root.len() <= KEY_MAX && root.chars().all(|c| c.is_ascii_alphabetic() || c == ' ') { name.to_owned() } else { String::new() }
    } else if name.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '$')) {
        code(name)
    } else {
        String::new()
    };
    (!kept.is_empty()).then(|| format!("{detached}{kept}").chars().take(CLASS_MAX).collect())
}

/// Whether `name`, a property's or a variable's, reads as code rather than as what someone keyed something by.
fn is_key(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= KEY_MAX && bytes.next().is_some_and(|first| first.is_ascii_alphabetic() || matches!(first, b'_' | b'$')) && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$'))
}

/// The `snapshot` part of the file, which says how its flat arrays are laid out.
#[derive(Deserialize)]
struct Head {
    meta: Meta,
}

#[derive(Deserialize)]
struct Meta {
    node_fields: Vec<String>,
    node_types: Vec<Value>,
    edge_fields: Vec<String>,
    edge_types: Vec<Value>,
}

/// Where each field is, and what the types are called.
struct Layout {
    node_width: usize,
    /// Of `type`, `name`, `self_size` and `edge_count`.
    node: [usize; 4],
    node_types: Vec<String>,
    edge_width: usize,
    /// Of `type`, `name_or_index` and `to_node`.
    edge: [usize; 3],
    edge_types: Vec<String>,
}

impl Layout {
    fn of(meta: &Meta) -> Option<Self> {
        let at = |fields: &[String], name: &str| fields.iter().position(|field| field == name);
        let names = |types: &[Value], at: usize| -> Option<Vec<String>> { types.get(at)?.as_array()?.iter().map(|name| name.as_str().map(str::to_owned)).collect() };
        let node = [at(&meta.node_fields, "type")?, at(&meta.node_fields, "name")?, at(&meta.node_fields, "self_size")?, at(&meta.node_fields, "edge_count")?];
        let edge = [at(&meta.edge_fields, "type")?, at(&meta.edge_fields, "name_or_index")?, at(&meta.edge_fields, "to_node")?];
        let (node_types, edge_types) = (names(&meta.node_types, node[0])?, names(&meta.edge_types, edge[0])?);
        (node_types.len() < 256 && edge_types.len() < 256).then_some(Self { node_width: meta.node_fields.len(), node, node_types, edge_width: meta.edge_fields.len(), edge, edge_types })
    }
}

/// Which strings of the table something names, by their index.
#[derive(Default)]
struct Named(Vec<u64>);

impl Named {
    /// Notes `index`: whether it can be one of a file no larger than `LARGEST`.
    fn note(&mut self, index: u64) -> bool {
        let word = (index / 64) as usize;
        if index > LARGEST / 3 {
            return false;
        }
        if self.0.len() <= word {
            self.0.resize(word + 1, 0);
        }
        self.0[word] |= 1 << (index % 64);
        true
    }

    fn has(&self, index: u64) -> bool {
        self.0.get((index / 64) as usize).is_some_and(|word| word >> (index % 64) & 1 == 1)
    }
}

/// What is read of the edges, the largest part.
#[derive(Clone, Copy, PartialEq)]
enum Want {
    /// Nothing: to count classes.
    Nothing,
    /// The names they have: to copy the file.
    Names,
    /// All of them: to find the path to an object.
    All,
}

/// A snapshot's columns, an entry for each node and each edge.
#[derive(Default)]
struct Snapshot {
    node_types: Vec<String>,
    edge_types: Vec<String>,
    kind: Vec<u8>,
    name: Vec<u32>,
    size: Vec<u64>,
    /// How many edges it has; they follow one another in the nodes' order.
    edges: Vec<u32>,
    edge_kind: Vec<u8>,
    /// Its name's index in the table of strings, or an array's index.
    edge_name: Vec<u32>,
    edge_to: Vec<u32>,
    /// The strings kept: class names, as `class_name` has them, and keys.
    classes: HashMap<u32, Box<str>>,
    keys: HashMap<u32, Box<str>>,
}

/// The copy of the file, while its bytes go into it as they are read.
struct Copied<W> {
    to: RefCell<W>,
    on: Cell<bool>,
    /// Why what the strings became couldn't be written: a JSON parser's error would say the file isn't one.
    failed: RefCell<Option<String>>,
}

impl<W: Write> Copied<W> {
    fn write<E: serde::de::Error>(&self, text: &str) -> Result<(), E> {
        self.to.borrow_mut().write_all(text.as_bytes()).map_err(|error| {
            self.failed.replace(Some(error.to_string()));
            E::custom("the copy couldn't be written")
        })
    }
}

/// Bytes read once, and copied while the copy is on.
struct Source<R, W> {
    from: R,
    read: u64,
    copy: Option<Rc<Copied<W>>>,
}

impl<R: Read, W: Write> Read for Source<R, W> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let count = self.from.read(into)?;
        self.read += count as u64;
        if self.read > LARGEST {
            return Err(io::Error::other(TOO_LARGE));
        }
        if let Some(copy) = self.copy.as_ref().filter(|copy| copy.on.get()) {
            copy.to.borrow_mut().write_all(&into[..count])?;
        }
        Ok(count)
    }
}

/// Reads the snapshot in `from`, `copy` getting all of it but its strings as it is read, and then those that are kept.
fn read<W: Write>(from: impl Read, want: Want, copy: Option<W>) -> Result<Snapshot, String> {
    let copy = copy.map(|to| Rc::new(Copied { to: RefCell::new(to), on: Cell::new(true), failed: RefCell::default() }));
    let mut json = serde_json::Deserializer::from_reader(Source { from, read: 0, copy: copy.clone() });
    let read = (&mut json).deserialize_map(Whole { want, copy: copy.as_deref() }).and_then(|snapshot| json.end().map(|()| snapshot));
    let snapshot = read.map_err(|error| match copy.as_ref().and_then(|copy| copy.failed.take()) {
        Some(failed) => failed,
        None if error.is_io() => error.to_string(),
        None => NOT_ONE.to_owned(),
    })?;
    if let Some(copy) = copy {
        copy.to.borrow_mut().flush().map_err(|error| error.to_string())?;
    }
    Ok(snapshot)
}

/// The whole file. Chromium writes its parts in one order, the strings last, which is what lets them be left out: another
/// order isn't read.
struct Whole<'a, W> {
    want: Want,
    copy: Option<&'a Copied<W>>,
}

impl<'de, W: Write> Visitor<'de> for Whole<'_, W> {
    type Value = Snapshot;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a heap snapshot")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Snapshot, A::Error> {
        let mut snapshot = Snapshot::default();
        let (mut layout, mut classes, mut keys) = (None::<Layout>, Named::default(), Named::default());
        let (mut nodes, mut edges, mut strings) = (false, false, false);
        while let Some(part) = map.next_key::<String>()? {
            if strings {
                return Err(A::Error::custom("a part after the strings"));
            }
            match (part.as_str(), &layout) {
                ("snapshot", None) => layout = Some(Layout::of(&map.next_value::<Head>()?.meta).ok_or_else(|| A::Error::custom("no layout"))?),
                ("nodes", Some(layout)) if !nodes => {
                    map.next_value_seed(Nodes { layout, snapshot: &mut snapshot, classes: &mut classes, keys: &mut keys })?;
                    nodes = true;
                }
                ("edges", Some(layout)) if nodes && !edges => {
                    map.next_value_seed(Edges { layout, want: self.want, snapshot: &mut snapshot, keys: &mut keys })?;
                    edges = true;
                }
                ("strings", Some(_)) if edges => {
                    if let Some(copy) = self.copy {
                        copy.on.set(false);
                    }
                    map.next_value_seed(Strings { copy: self.copy, snapshot: &mut snapshot, classes: &classes, keys: &keys })?;
                    strings = true;
                }
                ("snapshot" | "nodes" | "edges" | "strings", _) => return Err(A::Error::custom("the parts are in another order")),
                // Where code is, and how it was sampled: numbers, and nothing else goes into a copy.
                _ => map.next_value_seed(Numbers)?,
            }
        }
        let Some(layout) = layout.filter(|_| strings) else { return Err(A::Error::custom("a part is missing")) };
        if let Some(copy) = self.copy {
            copy.write("}")?;
        }
        snapshot.node_types = layout.node_types;
        snapshot.edge_types = layout.edge_types;
        Ok(snapshot)
    }
}

/// An array of numbers, or of such arrays, that nothing is read of.
struct Numbers;

impl<'de> DeserializeSeed<'de> for Numbers {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        from.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Numbers {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("numbers")
    }

    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq.next_element_seed(Numbers)?.is_some() {}
        Ok(())
    }
}

/// The flat array of the nodes.
struct Nodes<'a> {
    layout: &'a Layout,
    snapshot: &'a mut Snapshot,
    classes: &'a mut Named,
    keys: &'a mut Named,
}

impl<'de> DeserializeSeed<'de> for Nodes<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        from.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Nodes<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("the nodes")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let Layout { node_width, node: [kind, name, size, edges], node_types, .. } = self.layout;
        // What the name of a node of each type is kept as: a class's, a function's, or not at all.
        let names: Vec<(bool, bool)> = node_types.iter().map(|kind| (matches!(kind.as_str(), "object" | "native" | "synthetic"), kind == "closure")).collect();
        let mut fields = vec![0u64; *node_width];
        while let Some(first) = seq.next_element::<u64>()? {
            fields[0] = first;
            for field in &mut fields[1..] {
                *field = seq.next_element()?.ok_or_else(|| A::Error::custom("a node is cut"))?;
            }
            let wrong = || A::Error::custom("a node can't be that");
            let (class, function) = *names.get(fields[*kind] as usize).ok_or_else(wrong)?;
            let named = fields[*name];
            if (class && !self.classes.note(named)) || (function && !self.keys.note(named)) {
                return Err(wrong());
            }
            self.snapshot.kind.push(fields[*kind] as u8);
            self.snapshot.name.push(u32::try_from(named).map_err(|_| wrong())?);
            self.snapshot.size.push(fields[*size]);
            self.snapshot.edges.push(u32::try_from(fields[*edges]).map_err(|_| wrong())?);
        }
        Ok(())
    }
}

/// The flat array of the edges.
struct Edges<'a> {
    layout: &'a Layout,
    want: Want,
    snapshot: &'a mut Snapshot,
    keys: &'a mut Named,
}

impl<'de> DeserializeSeed<'de> for Edges<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        if self.want == Want::Nothing { Numbers.deserialize(from) } else { from.deserialize_seq(self) }
    }
}

impl<'de> Visitor<'de> for Edges<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("the edges")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let Layout { node_width, edge_width, edge: [kind, name, to], edge_types, .. } = self.layout;
        let indexed: Vec<bool> = edge_types.iter().map(|kind| matches!(kind.as_str(), "element" | "hidden")).collect();
        let nodes = self.snapshot.kind.len() as u64;
        let mut fields = vec![0u64; *edge_width];
        while let Some(first) = seq.next_element::<u64>()? {
            fields[0] = first;
            for field in &mut fields[1..] {
                *field = seq.next_element()?.ok_or_else(|| A::Error::custom("an edge is cut"))?;
            }
            let wrong = || A::Error::custom("an edge can't be that");
            let to = fields[*to] / *node_width as u64;
            let by_index = *indexed.get(fields[*kind] as usize).ok_or_else(wrong)?;
            if to >= nodes || (!by_index && !self.keys.note(fields[*name])) {
                return Err(wrong());
            }
            if self.want == Want::All {
                self.snapshot.edge_kind.push(fields[*kind] as u8);
                self.snapshot.edge_name.push(u32::try_from(fields[*name]).map_err(|_| wrong())?);
                self.snapshot.edge_to.push(u32::try_from(to).map_err(|_| wrong())?);
            }
        }
        Ok(())
    }
}

/// The table of strings: those that are kept, in their places, and empty ones in the copy for every other.
struct Strings<'a, W> {
    copy: Option<&'a Copied<W>>,
    snapshot: &'a mut Snapshot,
    classes: &'a Named,
    keys: &'a Named,
}

impl<'de, W: Write> DeserializeSeed<'de> for Strings<'_, W> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        from.deserialize_seq(self)
    }
}

impl<'de, W: Write> Visitor<'de> for Strings<'_, W> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("the strings")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let write = |text: &str| self.copy.map_or(Ok(()), |copy| copy.write(text));
        write(":[")?;
        let mut index = 0u64;
        while let Some((class, key)) = seq.next_element_seed(Text { class: self.classes.has(index), key: self.keys.has(index) })? {
            let at = u32::try_from(index).map_err(A::Error::custom)?;
            let kept = class.as_deref().or(key.as_deref()).unwrap_or_default();
            let kept = serde_json::to_string(kept).map_err(A::Error::custom)?;
            write(if index == 0 { "" } else { "," })?;
            write(&kept)?;
            self.snapshot.classes.extend(class.map(|class| (at, class)));
            self.snapshot.keys.extend(key.map(|key| (at, key)));
            index += 1;
        }
        write("]")
    }
}

/// One string, as the class or the key it is kept as. Read as bytes: V8 cuts a character beyond the first 65,536 to half of
/// one, which isn't text to a JSON parser.
struct Text {
    class: bool,
    key: bool,
}

impl<'de> DeserializeSeed<'de> for Text {
    type Value = (Option<Box<str>>, Option<Box<str>>);

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<Self::Value, D::Error> {
        from.deserialize_bytes(self)
    }
}

impl<'de> Visitor<'de> for Text {
    type Value = (Option<Box<str>>, Option<Box<str>>);

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a string")
    }

    fn visit_bytes<E: serde::de::Error>(self, text: &[u8]) -> Result<Self::Value, E> {
        if !self.class && !self.key {
            return Ok((None, None));
        }
        // More than either keeps of it, so a longer one isn't taken for a shorter.
        let text = String::from_utf8_lossy(&text[..text.len().min(CLASS_MAX * 8)]);
        let class = self.class.then(|| class_name(&text)).flatten().map(String::into_boxed_str);
        Ok((class, (self.key && is_key(&text)).then(|| text.into())))
    }
}

/// How many objects of each class, and how large.
#[derive(Default)]
struct Tally {
    nodes: u64,
    size: u64,
    classes: HashMap<String, (u64, u64)>,
}

impl Snapshot {
    /// The class DevTools has node `at` as, an object's by its name.
    fn class(&self, at: usize) -> &str {
        self.class_of(self.kind[at], self.name[at])
    }

    fn class_of(&self, kind: u8, name: u32) -> &str {
        let kind = self.node_types[usize::from(kind)].as_str();
        let of_object = |none| self.classes.get(&name).map_or(none, AsRef::as_ref);
        match kind {
            "hidden" => "(system)",
            "code" => "(compiled code)",
            "closure" => "Function",
            "regexp" => "RegExp",
            "object" => of_object("(object)"),
            "native" => of_object("(native)"),
            "synthetic" => "(synthetic)",
            "array" => "(array)",
            "string" => "(string)",
            "concatenated string" => "(concatenated string)",
            "sliced string" => "(sliced string)",
            "symbol" => "(symbol)",
            "number" => "(number)",
            "bigint" => "(bigint)",
            "object shape" => "(object shape)",
            // A type a newer V8 has.
            _ => "(other)",
        }
    }

    /// V8's own bookkeeping (`(system)`) and the roots count in the totals only.
    fn tally(&self) -> Tally {
        let mut by_name: HashMap<(u8, u32), (u64, u64)> = HashMap::new();
        for at in 0..self.kind.len() {
            let kind = self.kind[at];
            let of_class = matches!(self.node_types[usize::from(kind)].as_str(), "object" | "native");
            let (count, size) = by_name.entry((kind, if of_class { self.name[at] } else { 0 })).or_default();
            // As DevTools: what takes no memory of its own isn't counted.
            *count += u64::from(self.size[at] > 0);
            *size = size.saturating_add(self.size[at]);
        }
        let mut tally = Tally { nodes: self.kind.len() as u64, ..Default::default() };
        for ((kind, name), (count, size)) in by_name {
            tally.size = tally.size.saturating_add(size);
            if !matches!(self.node_types[usize::from(kind)].as_str(), "hidden" | "synthetic") && count > 0 {
                let class = tally.classes.entry(self.class_of(kind, name).to_owned()).or_default();
                *class = (class.0 + count, class.1.saturating_add(size));
            }
        }
        tally
    }

    /// Up to `limit` objects of the class `name`, the largest first, each with the shortest path that keeps it alive: from
    /// the root, over every edge but the weak ones.
    fn retainers(&self, name: &str, limit: usize) -> Result<Value, String> {
        let mut known: HashMap<(u8, u32), bool> = HashMap::new();
        let mut found: Vec<usize> = (0..self.kind.len()).filter(|at| *known.entry((self.kind[*at], self.name[*at])).or_insert_with(|| self.class(*at) == name)).collect();
        let count = found.len();
        if count == 0 {
            return Err("The snapshot has no object of that class: take its name from the snapshot's summary".into());
        }
        found.sort_by_key(|at| std::cmp::Reverse(self.size[*at]));
        found.truncate(limit);
        let firsts = self.firsts()?;
        let by = self.reached(&firsts, &found);
        let paths: Vec<Value> = found.iter().map(|at| json!({ "selfSize": self.size[*at], "steps": self.steps(*at, &firsts, &by) })).collect();
        Ok(json!({ "count": count, "paths": paths }))
    }

    /// Where each node's edges begin, and where the last's end.
    fn firsts(&self) -> Result<Vec<usize>, String> {
        let mut at = 0usize;
        let mut firsts = Vec::with_capacity(self.edges.len() + 1);
        for count in &self.edges {
            firsts.push(at);
            at += *count as usize;
        }
        firsts.push(at);
        if at == self.edge_to.len() { Ok(firsts) } else { Err(NOT_ONE.into()) }
    }

    /// The edge each node was first reached by from the root, until all of `wanted` were.
    fn reached(&self, firsts: &[usize], wanted: &[usize]) -> Vec<u32> {
        let weak: Vec<bool> = self.edge_types.iter().map(|kind| kind == "weak").collect();
        let mut by = vec![u32::MAX; self.kind.len()];
        let mut left = wanted.iter().filter(|at| **at != 0).count();
        let mut queue = std::collections::VecDeque::from([0usize]);
        while let Some(at) = queue.pop_front().filter(|_| left > 0) {
            for edge in firsts[at]..firsts[at + 1] {
                let to = self.edge_to[edge] as usize;
                if to == 0 || by[to] != u32::MAX || weak[usize::from(self.edge_kind[edge])] {
                    continue;
                }
                by[to] = edge as u32;
                left -= usize::from(wanted.contains(&to));
                queue.push_back(to);
            }
        }
        by
    }

    /// The steps from the root to node `at`, the middle of a long way left out: none for one only weak edges reach.
    fn steps(&self, at: usize, firsts: &[usize], by: &[u32]) -> Vec<Value> {
        let mut steps = Vec::new();
        let mut now = at;
        while now != 0 {
            let edge = by[now];
            if edge == u32::MAX {
                return Vec::new();
            }
            let edge = edge as usize;
            // The last node whose edges begin at or before it, past those with none.
            let holder = firsts.partition_point(|first| *first <= edge) - 1;
            steps.push(json!({ "class": self.label(now), "edge": self.edge(edge, holder) }));
            now = holder;
        }
        steps.push(json!({ "class": "(root)", "edge": null }));
        steps.reverse();
        if steps.len() > STEPS {
            let left_out = steps.len() - (STEPS - 1);
            steps.splice(STEPS / 2..STEPS / 2 + left_out, [json!({ "class": format!("({left_out} more)"), "edge": null })]);
        }
        steps
    }

    /// The class of a node on a path, a root's by its own name.
    fn label(&self, at: usize) -> &str {
        match self.class(at) {
            "(synthetic)" => self.classes.get(&self.name[at]).map_or("(synthetic)", AsRef::as_ref),
            class => class,
        }
    }

    /// An edge's name, when it reads as code, or its index in an array: what else it is keyed by may be anything the page
    /// was told.
    fn edge(&self, edge: usize, holder: usize) -> String {
        let name = self.edge_name[edge];
        let index_of_array = matches!(self.class(holder), "Array" | "(array)");
        match self.edge_types[usize::from(self.edge_kind[edge])].as_str() {
            "element" if index_of_array => name.to_string(),
            "element" | "hidden" => "[key]".into(),
            _ => self.keys.get(&name).map_or("[key]", AsRef::as_ref).to_owned(),
        }
    }
}

impl Tally {
    fn summary(&self) -> Value {
        let mut classes: Vec<_> = self.classes.iter().collect();
        classes.sort_by(|(a, (_, a_size)), (b, (_, b_size))| b_size.cmp(a_size).then_with(|| a.cmp(b)));
        let classes: Vec<Value> = classes.into_iter().take(CLASSES).map(|(name, (count, size))| json!({ "name": name, "count": count, "selfSize": size })).collect();
        json!({ "nodes": self.nodes, "selfSize": self.size, "classes": classes })
    }

    /// What grew from this one to `after`.
    fn compared(&self, after: &Self) -> Value {
        let mut grew: Vec<_> = after
            .classes
            .iter()
            .filter_map(|(name, now)| {
                let was = self.classes.get(name).copied().unwrap_or_default();
                (now.1 > was.1).then_some((name, was, *now))
            })
            .collect();
        grew.sort_by(|(a, a_was, a_now), (b, b_was, b_now)| (b_now.1 - b_was.1).cmp(&(a_now.1 - a_was.1)).then_with(|| a.cmp(b)));
        let classes: Vec<Value> = grew
            .into_iter()
            .take(CLASSES)
            .map(|(name, was, now)| json!({ "name": name, "countBefore": was.0, "countAfter": now.0, "sizeBefore": was.1, "sizeAfter": now.1 }))
            .collect();
        let totals = |tally: &Self| json!({ "nodes": tally.nodes, "selfSize": tally.size });
        json!({ "before": totals(self), "after": totals(after), "classes": classes })
    }
}

/// One file is read at a time: a large one takes as much memory as it is long.
static READING: Mutex<()> = Mutex::new(());

fn read_file(files: &Files, path: &str, want: Want) -> Result<Snapshot, String> {
    read(BufReader::with_capacity(1 << 20, files.open(path, policy::SCREENSHOTS)?), want, None::<io::Sink>)
}

/// What grew between the snapshots at `before` and `after`.
pub fn compare(files: &Files, before: &str, after: &str) -> Result<Value, String> {
    let _one = READING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = read_file(files, before, Want::Nothing)?.tally();
    Ok(before.compared(&read_file(files, after, Want::Nothing)?.tally()))
}

/// What keeps objects of the class `name` alive in the snapshot at `path`.
pub fn retainers(files: &Files, path: &str, name: &str, limit: usize) -> Result<Value, String> {
    let _one = READING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    read_file(files, path, Want::All)?.retainers(name, limit)
}

/// What the thread that writes a snapshot hears.
enum Told {
    /// A `HeapProfiler.addHeapSnapshotChunk`, unread.
    Chunk(Vec<u8>),
    /// All of them came, and the page may have been taken: or why not.
    End(Result<(), String>),
}

/// A snapshot being taken. Its chunks go to a thread of its own, which writes the file as they come.
pub struct Taking(mpsc::Sender<Told>);

impl Taking {
    /// Begins one of `web`'s profile at `path`, which is `named` by the agent; `then` hears on that thread how it went.
    pub fn start(web: &Path, path: PathBuf, named: bool, then: impl FnOnce(Result<Value, String>) + Send + 'static) -> Self {
        let (to, from) = mpsc::channel();
        let web = web.to_owned();
        std::thread::spawn(move || then(written(&web, &path, named, Chunks { from, now: Vec::new(), at: 0, end: None })));
        Self(to)
    }

    pub fn chunk(&self, message: &[u8]) {
        drop(self.0.send(Told::Chunk(message.to_vec())));
    }

    /// It is over: the file stays, or nothing of it does, for the reason in `verdict`.
    pub fn end(&self, verdict: Result<(), String>) {
        drop(self.0.send(Told::End(verdict)));
    }
}

/// The chunks' text, as it comes.
struct Chunks {
    from: mpsc::Receiver<Told>,
    now: Vec<u8>,
    at: usize,
    end: Option<Result<(), String>>,
}

impl Chunks {
    /// The next chunk's bytes, or none once it ended. A page that went without a word ended it as well.
    fn next(&mut self) -> Option<Vec<u8>> {
        if self.end.is_some() {
            return None;
        }
        match self.from.recv() {
            Ok(Told::Chunk(message)) => Some(message),
            Ok(Told::End(verdict)) => {
                self.end = Some(verdict);
                None
            }
            Err(_) => {
                self.end = Some(Err("The page closed while its memory snapshot was taken".into()));
                None
            }
        }
    }
}

impl Read for Chunks {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        #[derive(Deserialize)]
        struct Event {
            params: Chunk,
        }
        #[derive(Deserialize)]
        struct Chunk {
            chunk: String,
        }
        while self.at == self.now.len() {
            let Some(message) = self.next() else { return Ok(0) };
            self.now = serde_json::from_slice::<Event>(&message).map_err(|_| io::Error::other(NOT_ONE))?.params.chunk.into_bytes();
            self.at = 0;
        }
        let count = into.len().min(self.now.len() - self.at);
        into[..count].copy_from_slice(&self.now[self.at..self.at + count]);
        self.at += count;
        Ok(count)
    }
}

/// Writes the snapshot in `chunks` to `path`, once the page may have been taken: `{ path, bytes, summary }`.
fn written(web: &Path, path: &Path, named: bool, mut chunks: Chunks) -> Result<Value, String> {
    let files = Files::of(web);
    let mut partial = None;
    let saved = files.create(path, "heapsnapshot").and_then(|(file, beside)| {
        partial = Some(beside);
        let kept: File = file.try_clone().map_err(|error| error.to_string())?;
        let tally = read(BufReader::with_capacity(1 << 20, &mut chunks), Want::Names, Some(BufWriter::with_capacity(1 << 20, file)))?.tally();
        kept.sync_all().map_err(|error| error.to_string())?;
        Ok(tally)
    });
    // What Chromium and the page say of it, even of one that couldn't be written.
    while chunks.next().is_some() {}
    let done = chunks.end.take().unwrap_or(Ok(())).and(saved).and_then(|tally| {
        files.commit(partial.as_deref().ok_or("The memory snapshot wasn't written")?, path)?;
        let bytes = std::fs::metadata(path).map_err(|error| error.to_string())?.len();
        Ok(json!({ "path": path, "bytes": bytes, "summary": tally.summary() }))
    });
    match (&done, partial) {
        (Err(_), Some(partial)) => drop(std::fs::remove_file(partial)),
        (Ok(_), _) if !named => super::snapshot::prune(&web.join(policy::SCREENSHOTS), "heapsnapshot", KEPT),
        _ => {}
    }
    done
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The layout Chromium 158 writes.
    fn head(nodes: usize, edges: usize) -> Value {
        json!({
            "meta": {
                "node_fields": ["type", "name", "id", "self_size", "edge_count", "detachedness"],
                "node_types": [["hidden", "array", "string", "object", "code", "closure", "regexp", "number", "native", "synthetic", "concatenated string", "sliced string", "symbol", "bigint", "object shape"], "string", "number", "number", "number", "number"],
                "edge_fields": ["type", "name_or_index", "to_node"],
                "edge_types": [["context", "element", "property", "internal", "hidden", "shortcut", "weak"], "string_or_number", "node"],
            },
            "node_count": nodes, "edge_count": edges,
        })
    }

    const TYPES: [&str; 10] = ["hidden", "array", "string", "object", "code", "closure", "regexp", "number", "native", "synthetic"];
    const EDGES: [&str; 7] = ["context", "element", "property", "internal", "hidden", "shortcut", "weak"];

    /// A snapshot file of `nodes`, each `(type, name, size, edges)` and each edge `(type, name, to)`.
    type Node<'a> = (&'a str, &'a str, u64, &'a [(&'a str, &'a str, usize)]);

    pub fn file(nodes: &[Node]) -> String {
        let mut strings = vec!["<dummy>".to_owned()];
        let mut index = |text: &str| strings.iter().position(|known| known == text).unwrap_or_else(|| {
            strings.push(text.to_owned());
            strings.len() - 1
        });
        let (mut flat, mut edges) = (Vec::new(), Vec::new());
        for (at, (kind, name, size, out)) in nodes.iter().enumerate() {
            flat.extend([TYPES.iter().position(|known| known == kind).unwrap() as u64, index(name) as u64, at as u64 * 2 + 1, *size, out.len() as u64, 0]);
            for (kind, name, to) in *out {
                let name = if matches!(*kind, "element" | "hidden") { name.parse().unwrap() } else { index(name) as u64 };
                edges.extend([EDGES.iter().position(|known| known == kind).unwrap() as u64, name, *to as u64 * 6]);
            }
        }
        let list = |numbers: &[u64]| numbers.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
        format!(
            "{{\"snapshot\":{},\n\"nodes\":[{}],\n\"edges\":[{}],\n\"trace_function_infos\":[],\n\"trace_tree\":[],\n\"samples\":[],\n\"locations\":[0,5,0,1,2],\n\"strings\":{}}}",
            head(nodes.len(), edges.len() / 3),
            list(&flat),
            list(&edges),
            serde_json::to_string(&strings).unwrap()
        )
    }

    /// A root, the page's window, a store that keeps two rows in an array and one under a key, and what they hold.
    fn page() -> String {
        file(&[
            ("synthetic", "", 0, &[("shortcut", "window", 1), ("element", "1", 2), ("weak", "cache", 9)]),
            ("object", "Window / https://a.example", 40, &[("property", "store", 3), ("property", "ana@example.com", 8), ("element", "4155551234", 8)]),
            ("synthetic", "(GC roots)", 0, &[("element", "0", 1)]),
            ("object", "Store", 100, &[("property", "rows", 4), ("internal", "map", 10)]),
            ("object", "Array", 16, &[("element", "0", 5), ("element", "7", 6)]),
            ("object", "Row", 56, &[("property", "text", 7), ("property", "element", 11)]),
            ("object", "Row", 80, &[("weak", "owner", 9)]),
            ("string", "hunter2 typed by Ana", 900, &[]),
            ("object", "Row", 24, &[]),
            ("object", "Orphan", 8, &[]),
            ("hidden", "system / Map", 5000, &[]),
            ("native", "Detached <a href=\"https://a.example/?token=s3cret\">", 300, &[]),
        ])
    }

    fn snapshot(text: &str, want: Want) -> Result<Snapshot, String> {
        read(text.as_bytes(), want, None::<io::Sink>)
    }

    #[test]
    fn a_summary_counts_classes_by_size_and_names_no_text() {
        let summary = snapshot(&page(), Want::Nothing).unwrap().tally().summary();
        assert_eq!((summary["nodes"].as_u64(), summary["selfSize"].as_u64()), (Some(12), Some(40 + 100 + 16 + 56 + 80 + 900 + 24 + 8 + 5000 + 300)), "all of it");
        assert_eq!(
            summary["classes"],
            json!([
                { "name": "(string)", "count": 1, "selfSize": 900 },
                { "name": "Detached <a>", "count": 1, "selfSize": 300 },
                { "name": "Row", "count": 3, "selfSize": 160 },
                { "name": "Store", "count": 1, "selfSize": 100 },
                { "name": "Window", "count": 1, "selfSize": 40 },
                { "name": "Array", "count": 1, "selfSize": 16 },
                { "name": "Orphan", "count": 1, "selfSize": 8 },
            ]),
            "V8's own bookkeeping and the roots are in the totals alone"
        );
        let many: Vec<String> = (0..40).map(|n| format!("Class{n}")).collect();
        let nodes: Vec<Node> = many.iter().enumerate().map(|(n, name)| ("object", name.as_str(), n as u64 + 1, &[][..])).collect();
        let summary = snapshot(&file(&nodes), Want::Nothing).unwrap().tally().summary();
        assert_eq!((summary["classes"].as_array().unwrap().len(), &summary["classes"][0]["name"]), (30, &json!("Class39")));
    }

    #[test]
    fn a_comparison_names_the_classes_that_grew_the_most_first() {
        let after = file(&[
            ("synthetic", "", 0, &[]),
            ("object", "Row", 1000, &[]),
            ("object", "Row", 56, &[]),
            ("object", "Store", 90, &[]),
            ("object", "Added", 50, &[]),
        ]);
        let compared = snapshot(&page(), Want::Nothing).unwrap().tally().compared(&snapshot(&after, Want::Nothing).unwrap().tally());
        assert_eq!(compared["after"], json!({ "nodes": 5, "selfSize": 1196 }));
        assert_eq!(compared["before"]["nodes"], 12);
        assert_eq!(
            compared["classes"],
            json!([
                { "name": "Row", "countBefore": 3, "countAfter": 2, "sizeBefore": 160, "sizeAfter": 1056 },
                { "name": "Added", "countBefore": 0, "countAfter": 1, "sizeBefore": 0, "sizeAfter": 50 },
            ])
        );
    }

    #[test]
    fn retainers_are_the_shortest_paths_of_the_largest_objects_with_only_names_of_code() {
        let snapshot = snapshot(&page(), Want::All).unwrap();
        let found = snapshot.retainers("Row", 2).unwrap();
        assert_eq!((found["count"].clone(), found["paths"].as_array().unwrap().len()), (json!(3), 2));
        assert_eq!(
            found["paths"][0],
            json!({ "selfSize": 80, "steps": [
                { "class": "(root)", "edge": null },
                { "class": "Window", "edge": "window" },
                { "class": "Store", "edge": "store" },
                { "class": "Array", "edge": "rows" },
                { "class": "Row", "edge": "7" },
            ] })
        );
        assert_eq!(found["paths"][1]["selfSize"], 56);
        // Held under an address and a number: neither is told.
        let keyed = snapshot.retainers("Row", 3).unwrap()["paths"][2].clone();
        assert_eq!(keyed["steps"].as_array().unwrap().last().unwrap(), &json!({ "class": "Row", "edge": "[key]" }));
        assert_eq!(snapshot.retainers("(string)", 1).unwrap()["paths"][0]["steps"].as_array().unwrap().last().unwrap(), &json!({ "class": "(string)", "edge": "text" }));
        // Only weak edges reach it: nothing keeps it.
        assert_eq!(snapshot.retainers("Orphan", 1).unwrap()["paths"], json!([{ "selfSize": 8, "steps": [] }]));
        assert!(snapshot.retainers("Nothing", 1).unwrap_err().contains("no object of that class"));
        // A root by its own name, and a long way with its middle left out.
        let mut nodes: Vec<(&str, &str, u64, Vec<(&str, &str, usize)>)> = vec![("synthetic", "", 0, vec![("element", "0", 1)]), ("synthetic", "(Global handles)", 0, vec![("element", "9", 2)])];
        nodes.extend((2..100).map(|at| ("object", if at == 99 { "Last" } else { "Link" }, 8, if at == 99 { vec![] } else { vec![("property", "next", at + 1)] })));
        let nodes: Vec<Node> = nodes.iter().map(|(kind, name, size, edges)| (*kind, *name, *size, edges.as_slice())).collect();
        let chain = super::read(file(&nodes).as_bytes(), Want::All, None::<io::Sink>).unwrap().retainers("Last", 1).unwrap();
        let steps = chain["paths"][0]["steps"].as_array().unwrap();
        assert_eq!((steps.len(), &steps[1], &steps[20], steps.last().unwrap()), (STEPS, &json!({ "class": "(Global handles)", "edge": "[key]" }), &json!({ "class": "(61 more)", "edge": null }), &json!({ "class": "Last", "edge": "next" })));
    }

    #[test]
    fn a_class_and_a_key_are_kept_only_as_code_has_them() {
        for (raw, kept) in [
            ("Row", Some("Row")),
            ("Detached HTMLDivElement", Some("Detached HTMLDivElement")),
            ("<input value=\"hunter2\">", Some("<input>")),
            ("<my-field secret=\"x\">", Some("<my-field>")),
            ("Detached <a href=\"https://a.example/?token=s\">", Some("Detached <a>")),
            ("Window / https://a.example/?token=s", Some("Window")),
            ("blink::HeapVector<Member<Node>>", Some("blink::HeapVector")),
            ("system / Context / https://a.example", Some("system / Context")),
            ("(GC roots)", Some("(GC roots)")),
            ("(415) 555-1234", None),
            ("ana@example.com", None),
            ("Ana Smith", None),
            ("4155551234", None),
            ("", None),
            ("< a", None),
        ] {
            assert_eq!(class_name(raw).as_deref(), kept, "{raw}");
        }
        assert_eq!(class_name(&"A".repeat(300)).unwrap().len(), CLASS_MAX);
        for (name, key) in [("rows", true), ("$el", true), ("_x9", true), ("ana@example.com", false), ("two words", false), ("9lives", false), ("", false), ("žito", false)] {
            assert_eq!(is_key(name), key, "{name}");
        }
        assert!(is_key(&"a".repeat(50)) && !is_key(&"a".repeat(51)));
    }

    /// The file that is kept has no text of the page in it, only names of code, and reads as the snapshot it was made from.
    #[test]
    fn a_copy_has_no_text_and_reads_the_same() {
        let mut copy = Vec::new();
        let whole = read(page().as_bytes(), Want::Names, Some(&mut copy)).unwrap().tally().summary();
        let copy = String::from_utf8(copy).unwrap();
        for text in ["hunter2", "Ana", "ana@", "s3cret", "href", "https://", "dummy"] {
            assert!(!copy.contains(text), "{text} in {copy}");
        }
        for name in ["\"Row\"", "\"Detached <a>\"", "\"rows\"", "\"(GC roots)\""] {
            assert!(copy.contains(name), "{name}");
        }
        assert_eq!(snapshot(&copy, Want::Nothing).unwrap().tally().summary(), whole);
        assert_eq!(snapshot(&copy, Want::All).unwrap().retainers("Row", 3), snapshot(&page(), Want::All).unwrap().retainers("Row", 3));
        // All but the strings is as Chromium wrote it.
        let until = |text: &str| text[..text.find("\"strings\"").unwrap()].to_owned();
        assert_eq!(until(&copy), until(&page()));
    }

    #[test]
    fn what_isnt_a_snapshot_is_refused_and_never_quoted() {
        let good = page();
        let wrong = [
            String::new(),
            "not json".into(),
            "[1,2]".into(),
            r#"{"snapshot":{"meta":{"node_fields":[],"node_types":[],"edge_fields":[],"edge_types":[]}},"nodes":[],"edges":[],"strings":[]}"#.into(),
            good.replace("\"nodes\":[", "\"nodes\":[\"hunter2 typed by Ana\","),
            good.replace("\"nodes\":[9", "\"nodes\":[99"),
            good.replace("\"edges\":[", "\"edges\":[2,"),
            good.replace("\"locations\":[0", "\"locations\":[\"hunter2 typed by Ana\""),
            good.replace("\"strings\":[\"<dummy>\"", "\"strings\":[7"),
            good.replacen("\"nodes\"", "\"elsewhere\"", 1),
            good[..good.len() - 1].into(),
            format!("{good}x"),
            good.replace("]}", "],\"more\":[1]}"),
        ];
        for text in wrong {
            let why = snapshot(&text, Want::All).map(|snapshot| snapshot.kind.len()).unwrap_err();
            assert_eq!(why, NOT_ONE, "{text}");
        }
        // Edges that don't add up are found when they are walked.
        let short = good.replace("\"edges\":[5,", "\"edges\":[0,0,0,5,");
        assert!(short != good && snapshot(&short, Want::All).unwrap().retainers("Row", 1).is_err_and(|why| why == NOT_ONE));
        // Half a character, as V8 cuts one: the rest of the file is read.
        assert!(snapshot(&good.replace("hunter2 typed by Ana", "\\ud800x"), Want::Nothing).is_ok());
    }

    #[test]
    fn one_larger_than_a_gigabyte_is_refused() {
        let mut source = Source { from: io::repeat(b' '), read: LARGEST, copy: None::<Rc<Copied<io::Sink>>> };
        assert_eq!(source.read(&mut [0; 1]).unwrap_err().to_string(), TOO_LARGE);
    }

    /// Chunks as Chromium sends them, cut anywhere.
    fn chunked(taking: &Taking, text: &str) {
        for part in text.as_bytes().chunks(37) {
            let event = json!({ "method": "HeapProfiler.addHeapSnapshotChunk", "params": { "chunk": String::from_utf8_lossy(part) } });
            taking.chunk(event.to_string().as_bytes());
        }
    }

    #[test]
    fn a_snapshot_is_written_as_it_comes_and_stays_only_when_the_page_may_be_taken() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (web, path) = (root.join("plugin-web/browser.s"), root.join("out/a.heapsnapshot"));
        let take = |feed: &dyn Fn(&Taking)| {
            let (told, heard) = mpsc::channel();
            let taking = Taking::start(&web, path.clone(), true, move |done| drop(told.send(done)));
            feed(&taking);
            drop(taking);
            heard.recv_timeout(std::time::Duration::from_secs(20)).unwrap()
        };
        let saved = take(&|taking| {
            chunked(taking, &page());
            taking.end(Ok(()));
        })
        .unwrap();
        assert_eq!((saved["path"].as_str(), saved["bytes"].as_u64()), (path.to_str(), Some(std::fs::metadata(&path).unwrap().len())));
        assert_eq!(saved["summary"]["nodes"], 12);
        assert!(!std::fs::read_to_string(&path).unwrap().contains("hunter2"));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let files = Files::of(&web);
        assert!(compare(&files, path.to_str().unwrap(), path.to_str().unwrap()).unwrap()["classes"].as_array().unwrap().is_empty(), "nothing grew");
        assert_eq!(retainers(&files, path.to_str().unwrap(), "Row", 1).unwrap()["count"], 3);
        assert!(retainers(&files, "/etc/passwd", "Row", 1).unwrap_err().contains("outside the file roots"));

        // Refused, cut short, not one, or its page gone: nothing is left beside the one there was.
        let before = std::fs::read(&path).unwrap();
        let refused: [(&dyn Fn(&Taking), &str); 4] = [
            (&|taking| { chunked(taking, &page()); taking.end(Err("no".into())) }, "no"),
            (&|taking| { chunked(taking, &page()[..500]); taking.end(Ok(())) }, NOT_ONE),
            (&|taking| { taking.chunk(b"{}"); chunked(taking, &page()); taking.end(Ok(())) }, NOT_ONE),
            (&|taking| chunked(taking, &page()), "The page closed while its memory snapshot was taken"),
        ];
        for (feed, why) in refused {
            assert_eq!(take(feed), Err(why.to_owned()));
            assert_eq!((std::fs::read(&path).unwrap() == before, std::fs::read_dir(root.join("out")).unwrap().count()), (true, 1), "{why}");
        }
    }
}
