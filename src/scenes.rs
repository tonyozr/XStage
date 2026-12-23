use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
pub type Id = u32;
#[derive(Clone, Debug)]
pub struct Client {
    pub id: Id,
    pub app: String,
    pub label: String,
    pub hidden: bool,
}
/// What is known of a window that is not here: it went to another virtual
/// desktop, or was not listed for a moment. In memory only.
#[derive(Debug)]
struct Past {
    app: String,
    /// The windows of its scene then, itself too.
    group: Vec<Id>,
    /// The place of the scene among the others, and its own there.
    rank: (usize, usize),
    active: bool,
    owned: bool,
    since: Instant,
}
/// So many windows that went are remembered.
const PAST: usize = 500;
/// Windows minimized one after another within this went together.
const TOGETHER: Duration = Duration::from_millis(1500);

#[derive(Default, Debug)]
pub struct Scenes {
    pub groups: Vec<Vec<Id>>,
    pub active: Option<Id>,
    pub owned: HashSet<Id>,
    /// Put back among the cards and not minimized yet. It still has the
    /// focus, which must not bring its scene back.
    pub leaving: Option<Id>,
    pub visible: HashSet<Id>,
    parked: HashSet<Id>,
    labels: HashMap<Id, String>,
    apps: HashMap<Id, String>,
    past: HashMap<Id, Past>,
    /// Minimized last, out of the current scene.
    split: Option<(Instant, Vec<Id>)>,
}

impl Scenes {
    pub fn index(&self, id: Id) -> Option<usize> {
        self.groups.iter().position(|g| g.contains(&id))
    }
    pub fn current(&self) -> Option<usize> {
        self.index(self.active?)
    }
    pub fn app(&self, id: Id) -> &str {
        self.apps.get(&id).map(String::as_str).unwrap_or("")
    }
    pub fn sync(&mut self, clients: &[Client]) -> Vec<Id> {
        let live: HashSet<_> = clients.iter().map(|w| w.id).collect();
        self.remember(&live);
        let fallback = self
            .current()
            .and_then(|i| self.groups[i].iter().copied().find(|w| live.contains(w)));
        self.active = self.active.filter(|w| live.contains(w)).or(fallback);
        self.groups
            .iter_mut()
            .for_each(|g| g.retain(|w| live.contains(w)));
        self.groups.retain(|g| !g.is_empty());
        self.labels.retain(|id, _| live.contains(id));
        self.apps.retain(|w, _| live.contains(w));
        self.owned.retain(|w| live.contains(w));
        let visible: HashSet<_> = clients.iter().filter(|w| !w.hidden).map(|w| w.id).collect();
        self.leaving = self.leaving.filter(|id| visible.contains(id));
        self.parked
            .retain(|id| live.contains(id) && !visible.contains(id));
        let mut minimized = vec![];
        if let Some(i) = self.current() {
            minimized.extend(self.groups[i].iter().copied().filter(|id| {
                self.visible.contains(id) && !visible.contains(id) && !self.owned.contains(id)
            }));
            if !minimized.is_empty() {
                self.parked.extend(&minimized);
                if let Some(next) = self.groups[i]
                    .iter()
                    .rev()
                    .copied()
                    .find(|id| visible.contains(id))
                {
                    self.groups[i].retain(|id| !minimized.contains(id));
                    if self.active.is_some_and(|id| self.parked.contains(&id)) {
                        self.active = Some(next);
                    }
                    for &id in &minimized {
                        self.groups.insert(i + 1, vec![id]);
                    }
                    let now = Instant::now();
                    let mut all = minimized.clone();
                    if let Some((at, before)) = self.split.take()
                        && now - at < TOGETHER
                    {
                        all.extend(before);
                    }
                    self.split = Some((now, all));
                } else {
                    // A desktop-wide minimize keeps the scene intact, also
                    // when it was seen halfway.
                    if let Some((at, before)) = self.split.take()
                        && at.elapsed() < TOGETHER
                    {
                        let mates = &self.groups[i];
                        let back: Vec<Id> = (before.into_iter())
                            .filter(|id| self.parked.contains(id) && !mates.contains(id))
                            .collect();
                        self.groups[i].splice(0..0, back.iter().copied());
                        for (at, group) in self.groups.iter_mut().enumerate() {
                            group.retain(|id| at == i || !back.contains(id));
                        }
                        self.groups.retain(|g| !g.is_empty());
                    }
                    self.active = None;
                }
            }
        }
        self.visible = visible;
        self.recall(clients);
        for w in clients {
            self.labels.insert(w.id, w.label.clone());
            if self.apps.contains_key(&w.id) {
                continue;
            }
            let matches = |g: &Vec<Id>| {
                g.iter()
                    .any(|id| self.app(*id).eq_ignore_ascii_case(&w.app))
            };
            let target = self
                .current()
                .filter(|&i| matches(&self.groups[i]))
                .or_else(|| self.groups.iter().position(matches));
            if let Some(i) = target {
                self.groups[i].push(w.id);
            } else {
                self.groups.push(vec![w.id]);
            }
            self.apps.insert(w.id, w.app.clone());
        }
        minimized
    }
    /// Keeps what is known of the windows no longer there.
    fn remember(&mut self, live: &HashSet<Id>) {
        let since = Instant::now();
        for (i, group) in self.groups.iter().enumerate() {
            for (at, id) in group
                .iter()
                .enumerate()
                .filter(|(_, id)| !live.contains(id))
            {
                let past = Past {
                    app: self.app(*id).to_owned(),
                    group: group.clone(),
                    rank: (i, at),
                    active: self.active == Some(*id),
                    owned: self.owned.contains(id),
                    since,
                };
                self.past.insert(*id, past);
            }
        }
        if self.past.len() > PAST {
            let mut ages: Vec<_> = self.past.values().map(|p| p.since).collect();
            ages.sort();
            let oldest = ages[ages.len() - PAST];
            self.past.retain(|_, p| p.since >= oldest);
        }
    }
    /// Puts windows that are back into the scenes they were in, whatever
    /// other windows their applications have.
    fn recall(&mut self, clients: &[Client]) {
        let mut back: Vec<(&Client, Past)> = (clients.iter())
            .filter(|w| !self.apps.contains_key(&w.id))
            .filter_map(|w| Some((w, self.past.remove(&w.id)?)))
            // Another window may have got the number since.
            .filter(|(w, past)| past.app == w.app)
            .collect();
        back.sort_by_key(|(_, past)| past.rank);
        // First what was there: it says where the current scene is now.
        let mut current = self.current().map(|i| self.groups[i][0]);
        for (w, past) in back {
            let mates = |g: &Vec<Id>| g.iter().filter(|id| past.group.contains(id)).count();
            let best = (0..self.groups.len()).max_by_key(|&i| mates(&self.groups[i]));
            match best.filter(|&i| mates(&self.groups[i]) > 0) {
                Some(i) => self.groups[i].push(w.id),
                None => {
                    let at = past.rank.0.min(self.groups.len());
                    // The current scene stays the first.
                    let first = current.is_some_and(|c| self.groups[0].contains(&c));
                    self.groups.insert(at.max(first.into()), vec![w.id]);
                }
            }
            if past.active && current.is_none() {
                self.active = Some(w.id);
                current = self.active;
            }
            if past.owned && w.hidden {
                self.owned.insert(w.id);
            }
            self.apps.insert(w.id, w.app.clone());
        }
    }
    /// Whether these are the windows it has.
    pub fn is_of(&self, clients: &[Client]) -> bool {
        clients.len() == self.apps.len() && clients.iter().all(|w| self.apps.contains_key(&w.id))
    }
    /// For another virtual desktop: all windows go, with their scenes
    /// remembered. Tells which are to be shown again, for when they are
    /// back.
    pub fn part(&mut self) -> Vec<Id> {
        let show = self.owned.drain().collect();
        self.sync(&[]);
        self.split = None;
        show
    }
    pub fn shown(&mut self, id: Id) {
        self.owned.remove(&id);
        self.parked.remove(&id);
        self.visible.insert(id);
    }
    pub fn select(&mut self, id: Id) {
        let Some(next) = self.index(id) else { return };
        if next != 0 {
            let group = self.groups.remove(next);
            self.groups.insert(0, group);
        }
        self.active = Some(id);
    }
    pub fn pull(&mut self, id: Id) {
        if let (Some(from), Some(to)) = (self.index(id), self.current())
            && from != to
        {
            self.groups[from].retain(|&w| w != id);
            self.groups[to].push(id);
            self.groups.retain(|g| !g.is_empty());
            self.active = Some(id);
        }
    }
    /// Takes a window out of the current scene, into the scene of the card
    /// that shows `onto`, or one of its own. The last one leaves none
    /// current. False if it is not in the current scene.
    pub fn put_back(&mut self, id: Id, onto: Option<Id>) -> bool {
        let Some(from) = self.current().filter(|&i| self.groups[i].contains(&id)) else {
            return false;
        };
        let to = onto.and_then(|w| self.index(w)).filter(|&i| i != from);
        self.groups[from].retain(|&w| w != id);
        if self.active == Some(id) {
            self.active = self.groups[from].last().copied();
        }
        match to {
            Some(to) => self.groups[to].push(id),
            None => self.groups.insert(from + 1, vec![id]),
        }
        self.groups.retain(|g| !g.is_empty());
        self.leaving = Some(id);
        true
    }
    pub fn split(&mut self) {
        if let Some(i) = self.current()
            && self.groups[i].len() > 1
        {
            let id = self.active.unwrap();
            self.groups[i].retain(|&w| w != id);
            self.active = self.groups[i].last().copied();
            self.groups.insert(i + 1, vec![id]);
        }
    }
    /// The window each card shows, its label and all windows of its group.
    pub fn cards(&self) -> Vec<(Id, String, Vec<Id>)> {
        self.groups
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != self.current())
            .take(6)
            .map(|(_, g)| {
                let w = *g.last().unwrap();
                (w, self.labels[&w].clone(), g.clone())
            })
            .collect()
    }
    // Preserve windows the user minimized before XStage took control.
    pub fn changes(&self, clients: &[Client], explicit: Option<Id>) -> (Vec<Id>, Vec<Id>) {
        let Some(i) = self.current() else {
            let gone = |w: &&Client| {
                !w.hidden && self.leaving == Some(w.id) && !self.owned.contains(&w.id)
            };
            return (vec![], clients.iter().filter(gone).map(|w| w.id).collect());
        };
        let mut show = vec![];
        let mut hide = vec![];
        for w in clients {
            if self.groups[i].contains(&w.id) {
                if self.owned.contains(&w.id)
                    || (w.hidden
                        && (explicit == Some(w.id)
                            || (explicit.is_some() && self.parked.contains(&w.id))))
                {
                    show.push(w.id);
                }
            } else if !w.hidden && !self.owned.contains(&w.id) {
                hide.push(w.id);
            }
        }
        (show, hide)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(id: Id, app: &str) -> Client {
        Client {
            id,
            app: app.into(),
            label: app.into(),
            hidden: false,
        }
    }
    #[test]
    fn grouping_and_move() {
        let mut s = Scenes::default();
        let mut clients = vec![c(1, "Browser"), c(2, "browser"), c(3, "Editor")];
        s.sync(&clients);
        s.select(3);
        s.pull(2);
        clients.push(c(4, "Browser"));
        s.sync(&clients);
        assert_eq!(s.groups, vec![vec![3, 2, 4], vec![1]]);
        s.split();
        assert_eq!(s.groups, vec![vec![3, 4], vec![2], vec![1]]);
        s.select(1);
        assert_eq!(s.cards()[0].0, 4);
        clients.remove(0);
        s.sync(&clients);
        assert_eq!(s.current(), None);
    }
    #[test]
    fn user_minimized_is_not_owned() {
        let mut s = Scenes::default();
        let clients = [
            c(1, "A"),
            c(2, "B"),
            Client {
                hidden: true,
                ..c(3, "B")
            },
        ];
        s.sync(&clients);
        s.select(1);
        assert_eq!(s.changes(&clients, None), (vec![], vec![2]));
        s.owned.insert(2);
        s.select(2);
        assert_eq!(s.changes(&clients, None), (vec![2], vec![1]));
        s.sync(&clients[..1]);
        assert!(s.owned.is_empty());
    }
    #[test]
    fn minimize_one_then_restore_batch() {
        let mut s = Scenes::default();
        let mut clients = [c(1, "A"), c(2, "A"), c(3, "A")];
        s.sync(&clients);
        s.select(2);
        clients[1].hidden = true;
        assert_eq!(s.sync(&clients), [2]);
        assert_eq!(s.groups, [vec![1, 3], vec![2]]);
        assert_eq!(s.active, Some(3));
        // Some time later.
        s.split = None;
        clients.iter_mut().for_each(|w| w.hidden = true);
        s.sync(&clients);
        assert_eq!(s.active, None);
        assert_eq!(s.cards()[0].0, 3);
        assert!(s.owned.is_empty());
        s.select(3);
        assert_eq!(s.changes(&clients, Some(3)).0, [1, 3]);
    }
    #[test]
    fn scenes_come_back_with_their_desktop() {
        let mut s = Scenes::default();
        // Two windows of one app in two scenes, one of them with another.
        let one = [c(1, "A"), c(2, "A"), c(3, "B"), c(4, "C")];
        s.sync(&one);
        s.select(3);
        s.pull(2);
        s.select(3);
        s.owned.extend([1, 4]);
        assert_eq!(s.groups, [vec![3, 2], vec![1], vec![4]]);
        assert!(s.is_of(&one));
        let other = [c(8, "A"), c(9, "B")];
        assert!(!s.is_of(&other));
        let mut show = s.part();
        show.sort();
        assert_eq!(show, [1, 4]);
        assert!(s.groups.is_empty() && s.active.is_none() && s.owned.is_empty());
        // Another desktop has scenes of its own.
        s.sync(&other);
        s.select(9);
        s.pull(8);
        assert_eq!(s.groups, [vec![9, 8]]);
        assert!(s.part().is_empty());
        // Back, in any order, with a new window and one less.
        s.sync(&[c(5, "D"), c(2, "A"), c(1, "A"), c(3, "B")]);
        assert_eq!(s.groups, [vec![3, 2], vec![1], vec![5]]);
        assert_eq!(s.active, Some(3));
        s.part();
        s.sync(&other);
        assert_eq!((&s.groups[..], s.active), (&[vec![9, 8]][..], Some(8)));
    }
    #[test]
    fn a_window_unlisted_for_a_moment_keeps_its_scene() {
        let mut s = Scenes::default();
        let mut all = [c(1, "A"), c(2, "B"), c(3, "B"), c(4, "C")];
        s.sync(&all);
        s.select(1);
        s.pull(2);
        s.select(1);
        s.owned.extend([3, 4]);
        for id in [3, 4] {
            all[id - 1].hidden = true;
        }
        s.sync(&all);
        assert_eq!(s.groups, [vec![1, 2], vec![3], vec![4]]);
        // Of the current scene, and of a card.
        s.sync(&[all[0].clone(), all[3].clone()]);
        assert_eq!(s.groups, [vec![1], vec![4]]);
        s.sync(&all);
        assert_eq!(s.groups, [vec![1, 2], vec![3], vec![4]]);
        assert_eq!(s.active, Some(1));
        assert_eq!(s.owned, HashSet::from([3, 4]), "minimized by us still");
        // The number of a window that was closed goes to another app.
        s.sync(&all[..1]);
        s.sync(&[all[0].clone(), c(2, "C")]);
        assert_eq!(s.groups, [vec![1], vec![2]]);
    }
    #[test]
    fn a_scene_minimized_one_by_one_stays_whole() {
        let mut s = Scenes::default();
        let mut all = [c(1, "A"), c(2, "A"), c(3, "A"), c(4, "B")];
        s.sync(&all);
        s.select(3);
        for id in [1, 2, 3] {
            all[id - 1].hidden = true;
            s.sync(&all);
        }
        assert_eq!(s.active, None);
        assert_eq!(s.groups.len(), 2);
        let mut whole = s.groups[0].clone();
        whole.sort();
        assert_eq!(whole, [1, 2, 3]);
    }
    #[test]
    fn put_back() {
        let mut s = Scenes::default();
        let clients = [c(1, "A"), c(2, "A"), c(3, "B"), c(4, "C")];
        s.sync(&clients);
        s.select(2);
        s.owned.extend([3, 4]);
        assert!(!s.put_back(3, None), "not in the current scene");
        // Beside the cards: a scene of its own, the first one.
        assert!(s.put_back(2, None));
        assert_eq!(s.groups, [vec![1], vec![2], vec![3], vec![4]]);
        assert_eq!((s.active, s.cards()[0].0), (Some(1), 2));
        assert_eq!(s.changes(&clients, Some(1)), (vec![], vec![2]));
        s.owned.insert(2);
        // Onto a card, the last window of the scene: none is current.
        assert!(s.put_back(1, Some(3)));
        assert_eq!(s.groups, [vec![2], vec![3, 1], vec![4]]);
        assert_eq!(s.active, None);
        assert_eq!(s.changes(&clients, None), (vec![], vec![1]));
        s.owned.insert(1);
        assert_eq!(s.changes(&clients, None), (vec![], vec![]));
        // Minimized: it may be brought back by any means.
        let hidden = clients.map(|w| Client { hidden: true, ..w });
        s.sync(&hidden);
        assert_eq!(s.leaving, None);
    }
    #[test]
    fn six_cards() {
        let mut s = Scenes::default();
        s.sync(&(1..10).map(|id| c(id, &id.to_string())).collect::<Vec<_>>());
        for id in [9, 7, 2, 7, 3] {
            s.select(id);
        }
        assert_eq!(
            s.cards().iter().map(|c| c.0).collect::<Vec<_>>(),
            [7, 2, 9, 1, 4, 5]
        );
        assert_eq!(s.cards().len(), 6);
        assert!(s.cards().iter().all(|(id, ..)| *id != 3));
    }
}
