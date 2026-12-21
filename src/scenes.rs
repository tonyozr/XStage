use std::collections::{HashMap, HashSet};
pub type Id = u32;
#[derive(Clone, Debug)]
pub struct Client {
    pub id: Id,
    pub app: String,
    pub label: String,
    pub hidden: bool,
}
#[derive(Default, Debug)]
pub struct Scenes {
    pub groups: Vec<Vec<Id>>,
    pub active: Option<Id>,
    pub owned: HashSet<Id>,
    /// Put back among the cards and not minimized yet. It still has the
    /// focus, which must not bring its scene back.
    pub leaving: Option<Id>,
    visible: HashSet<Id>,
    parked: HashSet<Id>,
    labels: HashMap<Id, String>,
    apps: HashMap<Id, String>,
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
                } else {
                    // A desktop-wide minimize keeps the scene intact.
                    self.active = None;
                }
            }
        }
        self.visible = visible;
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
        clients.iter_mut().for_each(|w| w.hidden = true);
        s.sync(&clients);
        assert_eq!(s.active, None);
        assert_eq!(s.cards()[0].0, 3);
        assert!(s.owned.is_empty());
        s.select(3);
        assert_eq!(s.changes(&clients, Some(3)).0, [1, 3]);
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
