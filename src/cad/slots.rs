//! Things by ids that stay, of which several people can make some at once.

/// Ids are numbered from here up by who made what has them.
pub(crate) const SITE: u32 = 32;

/// Things in the order of their ids. One that was taken out leaves its id
/// behind, so that no other gets it.
#[derive(Clone)]
pub(crate) struct Slots<T> {
    all: Vec<(u64, Option<T>)>,
    /// Who makes new ones.
    pub(crate) site: u32,
}

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Slots {
            all: Vec::new(),
            site: 0,
        }
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Slots<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map()
            .entries(self.all.iter().map(|s| (s.0, &s.1)))
            .finish()
    }
}

impl<T: PartialEq> PartialEq for Slots<T> {
    fn eq(&self, other: &Self) -> bool {
        self.all == other.all
    }
}

impl<T> Slots<T> {
    fn find(&self, id: u64) -> Result<usize, usize> {
        // Most are numbered from 0 without a gap.
        let guess = id.min(self.all.len() as u64) as usize;
        match self.all.get(guess) {
            Some(s) if s.0 == id => Ok(guess),
            _ => self.all.binary_search_by_key(&id, |s| s.0),
        }
    }

    /// Its place among all, those taken out too.
    pub(crate) fn at(&self, id: u64) -> Option<usize> {
        self.find(id).ok()
    }

    /// Where the next one goes.
    pub(crate) fn next(&self) -> u64 {
        let first = u64::from(self.site) << SITE;
        let end = self.find(first + (1 << SITE)).unwrap_or_else(|i| i);
        match end.checked_sub(1).map(|i| self.all[i].0) {
            Some(last) if last >= first => last + 1,
            _ => first,
        }
    }

    pub(crate) fn push(&mut self, v: T) -> u64 {
        let id = self.next();
        self.put(id, Some(v));
        id
    }

    pub(crate) fn put(&mut self, id: u64, v: Option<T>) {
        match self.find(id) {
            Ok(i) => self.all[i].1 = v,
            Err(i) => self.all.insert(i, (id, v)),
        }
    }

    pub(crate) fn take(&mut self, id: u64) -> Option<T> {
        let i = self.at(id)?;
        self.all[i].1.take()
    }

    pub(crate) fn get(&self, id: u64) -> Option<&T> {
        self.all[self.at(id)?].1.as_ref()
    }

    pub(crate) fn get_mut(&mut self, id: u64) -> Option<&mut T> {
        let i = self.at(id)?;
        self.all[i].1.as_mut()
    }

    pub(crate) fn has(&self, id: u64) -> bool {
        self.get(id).is_some()
    }

    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = (u64, &T)> {
        self.all.iter().filter_map(|s| Some((s.0, s.1.as_ref()?)))
    }

    pub(crate) fn iter_mut(&mut self) -> impl Iterator<Item = (u64, &mut T)> {
        let all = self.all.iter_mut();
        all.filter_map(|s| Some((s.0, s.1.as_mut()?)))
    }

    pub(crate) fn values(&self) -> impl DoubleEndedIterator<Item = &T> {
        self.iter().map(|s| s.1)
    }

    /// Each with its id, those taken out as `None`.
    pub(crate) fn all(&self) -> &[(u64, Option<T>)] {
        &self.all
    }

    /// How many there are or were.
    pub(crate) fn len(&self) -> usize {
        self.all.len()
    }
}

impl<T> FromIterator<(u64, Option<T>)> for Slots<T> {
    fn from_iter<I: IntoIterator<Item = (u64, Option<T>)>>(all: I) -> Self {
        let mut out = Slots::default();
        for (id, v) in all {
            out.put(id, v);
        }
        out
    }
}
