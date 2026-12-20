use std::collections::{HashMap, HashSet};
pub type Id = u32;
#[derive(Clone, Debug)]
pub struct Client {
    pub id: Id,
    pub app: String,
    pub hidden: bool,
}
#[derive(Default, Debug)]
pub struct Scenes {
    pub groups: Vec<Vec<Id>>,
    pub active: Option<Id>,
    pub owned: HashSet<Id>,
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
    pub fn sync(&mut self, clients: &[Client]) {
        let live: HashSet<_> = clients.iter().map(|w| w.id).collect();
        let fallback = self
            .current()
            .and_then(|i| self.groups[i].iter().copied().find(|w| live.contains(w)));
        self.active = self.active.filter(|w| live.contains(w)).or(fallback);
        self.groups
            .iter_mut()
            .for_each(|g| g.retain(|w| live.contains(w)));
        self.groups.retain(|g| !g.is_empty());
        self.apps.retain(|w, _| live.contains(w));
        self.owned.retain(|w| live.contains(w));
        for w in clients {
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
    }
    pub fn select(&mut self, id: Id) {
        let Some(next) = self.index(id) else { return };
        if let Some(old) = self.current() {
            self.groups.swap(old, next);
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
    pub fn split(&mut self) {
        if let Some(i) = self.current()
            && self.groups[i].len() > 1
        {
            let id = self.active.unwrap();
            self.groups[i].retain(|&w| w != id);
            self.active = self.groups[i].last().copied();
            self.groups.push(vec![id]);
        }
    }
    pub fn cards(&self) -> Vec<(Id, String)> {
        self.groups
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != self.current())
            .take(6)
            .map(|(_, g)| {
                let w = *g.last().unwrap();
                (
                    w,
                    if g.len() > 1 {
                        format!("{}  +{}", self.app(w), g.len() - 1)
                    } else {
                        self.app(w).into()
                    },
                )
            })
            .collect()
    }
    // Preserve windows the user minimized before XStage took control.
    pub fn changes(&self, clients: &[Client], explicit: Option<Id>) -> (Vec<Id>, Vec<Id>) {
        let Some(i) = self.current() else {
            return Default::default();
        };
        let mut show = vec![];
        let mut hide = vec![];
        for w in clients {
            if self.groups[i].contains(&w.id) {
                if self.owned.contains(&w.id) || (w.hidden && explicit == Some(w.id)) {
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
        assert_eq!(s.groups, vec![vec![1], vec![3, 2, 4]]);
        s.split();
        assert_eq!(s.groups, vec![vec![1], vec![3, 4], vec![2]]);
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
    fn six_cards() {
        let mut s = Scenes::default();
        s.sync(&(1..10).map(|id| c(id, &id.to_string())).collect::<Vec<_>>());
        s.select(3);
        assert_eq!(s.cards().len(), 6);
        assert!(s.cards().iter().all(|(id, _)| *id != 3));
    }
}
