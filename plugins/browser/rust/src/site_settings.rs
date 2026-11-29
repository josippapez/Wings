//! The Sites agents can use section of the Browser's settings: the sites with imported sign-ins, each with a switch. Wings
//! keeps which are on (`webSites`), never this plugin.

use std::cell::RefCell;
use serde_json::Value;
use wings_plugin::{
    host,
    task::spawn,
    ui::{self, Entry, Node, button, entry, error_state, muted, rows_card, search_field, section, text, toast},
};

/// How many sites show before Show all.
const SHOWN: usize = 6;

#[derive(Default)]
struct State {
    /// Each site, and whether agents may use it: those first as the page last read the list, so one just switched stays put.
    sites: Option<Result<Vec<(String, bool)>, String>>,
    search: String,
    all: bool,
    problem: Option<String>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(change: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|state| change(&mut state.borrow_mut()))
}

fn parse(answer: &Value) -> Vec<(String, bool)> {
    answer.as_array().into_iter().flatten().filter_map(|site| Some((site["site"].as_str()?.to_owned(), site["allowed"] == true))).collect()
}

pub fn load() {
    spawn(async {
        let sites = host::web_sites().await.map(|answer| {
            let mut sites = parse(&answer);
            sites.sort_by_key(|(_, allowed)| !allowed);
            sites
        });
        with(|state| state.sites = Some(sites));
    });
}

/// Lets agents use `site` or not, which the host does only right after the click this runs in.
fn set(site: &str, on: bool) {
    with(|state| state.problem = None);
    let url = format!("https://{site}/");
    spawn(async move {
        let answer = if on { host::web_sites_allow(&url).await } else { host::web_sites_block(&url).await };
        with(|state| match answer {
            Ok(list) => {
                let now = parse(&list);
                if let Some(Ok(sites)) = &mut state.sites {
                    for (site, allowed) in sites {
                        *allowed = now.iter().any(|(name, on)| name == site && *on);
                    }
                }
            }
            Err(error) => state.problem = Some(error),
        });
    });
}

/// The section, when there are such sites.
pub fn view() -> Option<Node> {
    with(|state| {
        let sites = match state.sites.as_ref()? {
            Ok(sites) if sites.is_empty() => return None,
            Ok(sites) => sites,
            Err(error) => return Some(error_state("Couldn't read the sites agents can use", error, Some(("Try again", Box::new(load))))),
        };
        let wanted = state.search.trim().to_lowercase();
        let found: Vec<_> = sites.iter().filter(|(site, _)| site.contains(&wanted)).collect();
        let most = if state.all || !wanted.is_empty() { found.len() } else { SHOWN.max(found.iter().filter(|(_, allowed)| *allowed).count()) };
        let mut rows: Vec<Node> = found
            .iter()
            .take(most)
            .map(|(site, allowed)| {
                let name = site.clone();
                let toggle = ui::checkbox("", *allowed, move |on| set(&name, on)).prop("switch", true).aria_label(site);
                entry(Entry { lead: None, title: text(site.as_str()).prop("truncate", true).prop("title", site.as_str()), detail: None, trailing: Some(toggle) }).key(site.as_str())
            })
            .collect();
        if rows.is_empty() {
            rows.push(entry(Entry { lead: None, title: muted("No site by that name"), detail: None, trailing: None }));
        }
        if found.len() > most {
            let all = button("Show all", "outline", false, || with(|state| state.all = true)).size("sm");
            rows.push(entry(Entry { lead: None, title: muted(format!("{} more sites", found.len() - most)), detail: None, trailing: Some(all) }).key("more"));
        }
        // In the card as its first row: a section lines its heading up with a card that is all it has.
        if sites.len() > SHOWN {
            let search = search_field("Search sites", "", |text| with(|state| state.search = text.to_owned()));
            rows.insert(0, entry(Entry { lead: None, title: search, detail: None, trailing: None }).key("search"));
        }
        let words = "Sites you imported sign-ins for, or reached from one. Agents use a site that is on signed in as you, and ask you before they use any other.";
        Some(section("Sites agents can use", Some(words), [rows_card(rows)]))
    })
}

/// What went wrong with the last switch, floating over the page.
pub fn problem() -> Option<Node> {
    with(|state| state.problem.clone()).map(|problem| toast("danger", problem, || with(|state| state.problem = None)).key("sites-problem"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::rc::Rc;
    use wings_plugin::host::testing;

    fn drawn() -> String {
        view().map_or(String::new(), |view| ui::export(vec![view]).0.to_string())
    }

    /// Answers `webSites` with `sites`, of which `allow` and `block` switch one; keeps what was asked.
    fn host_keeps(sites: &[(&str, bool)]) -> Rc<RefCell<Vec<Value>>> {
        let list = Rc::new(RefCell::new(sites.iter().map(|(site, on)| (site.to_string(), *on)).collect::<Vec<_>>()));
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        testing::answer(move |method, params| {
            assert_eq!(method, "webSites");
            seen.borrow_mut().push(params.clone());
            for (site, on) in list.borrow_mut().iter_mut().filter(|(site, _)| params["url"] == format!("https://{site}/")) {
                assert!(!site.is_empty());
                *on = params["action"] == "allow";
            }
            Ok(list.borrow().iter().map(|(site, on)| json!({ "site": site, "allowed": on })).collect())
        });
        with(|state| *state = State::default());
        load();
        testing::settle();
        asked
    }

    #[test]
    fn with_no_imported_sign_ins_there_is_no_section() {
        host_keeps(&[]);
        assert_eq!(drawn(), "");
    }

    #[test]
    fn the_sites_agents_may_use_come_first_and_the_rest_wait_behind_show_all_and_search() {
        let names: Vec<String> = (0..9).map(|n| format!("site{n}.com")).collect();
        let sites: Vec<(&str, bool)> = names.iter().map(|name| (name.as_str(), name == "site8.com")).collect();
        host_keeps(&sites);
        let now = drawn();
        assert!(now.find("site8.com").unwrap() < now.find("site0.com").unwrap(), "{now}");
        assert!(now.contains("site4.com") && !now.contains("site5.com") && now.contains("3 more sites") && now.contains("Show all") && now.contains("Search sites"), "{now}");
        with(|state| state.search = " SITE7 ".into());
        assert!(drawn().contains("site7.com") && !drawn().contains("site0.com"));
        with(|state| state.search = "nope".into());
        assert!(drawn().contains("No site by that name"));
        with(|state| (state.search, state.all) = (String::new(), true));
        assert!(drawn().contains("site7.com") && !drawn().contains("Show all"));
    }

    #[test]
    fn a_switch_lets_agents_use_the_site_and_keeps_them_out_again_without_the_row_moving() {
        let asked = host_keeps(&[("a.com", false), ("b.com", false)]);
        set("b.com", true);
        testing::settle();
        assert_eq!(asked.borrow().last(), Some(&json!({ "action": "allow", "url": "https://b.com/" })));
        assert!(drawn().find("a.com").unwrap() < drawn().find("b.com").unwrap());
        assert!(with(|state| state.sites.clone().unwrap().unwrap()[1].1));
        set("b.com", false);
        testing::settle();
        assert_eq!(asked.borrow().last(), Some(&json!({ "action": "block", "url": "https://b.com/" })));
        assert!(!with(|state| state.sites.clone().unwrap().unwrap()[1].1));
        testing::answer(|_, _| Err("no".into()));
        set("b.com", true);
        testing::settle();
        assert!(problem().is_some() && !with(|state| state.sites.clone().unwrap().unwrap()[1].1));
    }
}
