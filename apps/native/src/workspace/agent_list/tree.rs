//! Where each agent of the Agents section goes: under the header of its project, and an agent that another agent opened
//! under the row of the one that opened it, wherever it runs. Pure, so it is tested without a window.

use std::path::PathBuf;

/// One agent, as it is placed.
pub(super) struct Entry {
    /// The project it runs in; none for a one-off terminal's.
    pub project: Option<PathBuf>,
    /// The Claude Code session it runs, which another agent names as its opener.
    pub session: Option<String>,
    /// The session of the agent that opened it.
    pub opener: Option<String>,
}

/// An agent's place in a group: by its index among the entries, with the agents it opened.
pub(super) struct Node {
    pub at: usize,
    pub children: Vec<Node>,
}

impl Node {
    fn count(&self) -> usize {
        1 + self.children.iter().map(Node::count).sum::<usize>()
    }
}

/// The agents of one project, and those they opened.
pub(super) struct Group {
    pub project: Option<PathBuf>,
    pub roots: Vec<Node>,
}

impl Group {
    /// How many agents the group shows, the ones nested under another included.
    pub fn count(&self) -> usize {
        self.roots.iter().map(Node::count).sum()
    }
}

/// The groups in the order their first agent comes in `entries`, each with its agents in that order. An agent whose
/// opener is another entry's session is nested under that entry, in the opener's group; the rest are the roots of their
/// own project's group.
pub(super) fn arrange(entries: &[Entry]) -> Vec<Group> {
    let mut parent: Vec<Option<usize>> = entries
        .iter()
        .enumerate()
        .map(|(at, entry)| {
            let opener = entry.opener.as_deref()?;
            let up = entries.iter().position(|other| other.session.as_deref() == Some(opener))?;
            (up != at).then_some(up)
        })
        .collect();
    // Two agents that name each other would both vanish from the list: the one met first stays a root.
    for start in 0..entries.len() {
        let (mut at, mut steps) = (start, 0);
        while let Some(up) = parent[at] {
            at = up;
            steps += 1;
            if at == start || steps > entries.len() {
                parent[start] = None;
                break;
            }
        }
    }
    fn grow(at: usize, parent: &[Option<usize>]) -> Node {
        let children = (0..parent.len()).filter(|child| parent[*child] == Some(at)).map(|child| grow(child, parent)).collect();
        Node { at, children }
    }
    let mut groups: Vec<Group> = Vec::new();
    for at in (0..entries.len()).filter(|at| parent[*at].is_none()) {
        let node = grow(at, &parent);
        match groups.iter_mut().find(|group| group.project == entries[at].project) {
            Some(group) => group.roots.push(node),
            None => groups.push(Group { project: entries[at].project.clone(), roots: vec![node] }),
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(project: &str, session: Option<&str>, opener: Option<&str>) -> Entry {
        Entry { project: (!project.is_empty()).then(|| project.into()), session: session.map(Into::into), opener: opener.map(Into::into) }
    }

    fn shape(groups: &[Group]) -> Vec<(String, Vec<(usize, Vec<usize>)>)> {
        groups
            .iter()
            .map(|group| (group.project.as_ref().map_or(String::new(), |p| p.to_string_lossy().into_owned()), group.roots.iter().map(|node| (node.at, node.children.iter().map(|child| child.at).collect())).collect()))
            .collect()
    }

    #[test]
    fn agents_group_under_their_project_in_the_order_they_came() {
        let entries = [entry("/a", None, None), entry("/b", None, None), entry("/a", None, None), entry("", None, None)];
        let groups = arrange(&entries);
        assert_eq!(shape(&groups), [("/a".into(), vec![(0, vec![]), (2, vec![])]), ("/b".into(), vec![(1, vec![])]), (String::new(), vec![(3, vec![])])]);
        assert_eq!(groups[0].count(), 2);
    }

    #[test]
    fn a_chat_an_agent_opened_nests_under_it_even_in_another_project() {
        let entries = [entry("/a", Some("s1"), None), entry("/b", Some("s2"), Some("s1")), entry("/b", Some("s3"), None), entry("/a", None, Some("gone"))];
        let groups = arrange(&entries);
        // The child of /a's agent is under it, not in /b's group; the one whose opener isn't listed stays in its own project.
        assert_eq!(shape(&groups), [("/a".into(), vec![(0, vec![1]), (3, vec![])]), ("/b".into(), vec![(2, vec![])])]);
        assert_eq!(groups[0].count(), 3);
        assert_eq!(groups[1].count(), 1);
    }

    #[test]
    fn a_chain_nests_level_by_level_and_a_loop_loses_no_agent() {
        let chain = [entry("/a", Some("s1"), None), entry("/a", Some("s2"), Some("s1")), entry("/a", Some("s3"), Some("s2"))];
        let groups = arrange(&chain);
        assert_eq!(groups[0].roots[0].children[0].children[0].at, 2);
        let looped = [entry("/a", Some("s1"), Some("s2")), entry("/a", Some("s2"), Some("s1"))];
        assert_eq!(arrange(&looped)[0].count(), 2);
        let own = [entry("/a", Some("s1"), Some("s1"))];
        assert_eq!(arrange(&own)[0].count(), 1);
    }
}
