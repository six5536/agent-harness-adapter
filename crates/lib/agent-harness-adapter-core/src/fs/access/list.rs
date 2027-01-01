//! What an access control list lets each user do with a file, and what a file
//! without the list can let them do. A file without a list counts as one whose
//! list has only the three entries that its mode gives.

/// The permission to read, as in one digit of a mode.
const READ: u32 = 0o4;

/// To whom an entry of a list applies.
#[cfg_attr(
    not(any(test, target_os = "linux")),
    expect(dead_code, reason = "only a list of Linux has named users and groups")
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Who {
    Owner,
    User(u32),
    /// The file's group.
    Group,
    NamedGroup(u32),
    /// Nobody: the entry limits those of the named users and of every group. The
    /// system shows it as the group's permissions in the mode.
    Mask,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) who: Who,
    /// The permissions, as one digit of a mode.
    pub(super) bits: u32,
}

/// The entries of a list, in the order that the system requires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct List(pub(super) Vec<Entry>);

impl List {
    /// The list of a file that has the mode `mode` and no other list.
    pub(super) fn from_mode(mode: u32) -> Self {
        let entry = |who, shift: u32| Entry {
            who,
            bits: mode >> shift & 0o7,
        };
        Self(vec![
            entry(Who::Owner, 6),
            entry(Who::Group, 3),
            entry(Who::Other, 0),
        ])
    }

    /// The mode of a file with this list, whose group's digit is the mask.
    pub(super) fn mode(&self) -> u32 {
        let group = self.mask().unwrap_or_else(|| self.common(&[Who::Group]));
        digits(
            self.common(&[Who::Owner]),
            group,
            self.common(&[Who::Other]),
        )
    }

    /// The mode of a file without a list, with which nobody can do more than with
    /// this list. Without the list, a named user is a member of the file's group
    /// or another user, and a member of a named group is another user.
    pub(super) fn mode_alone(&self) -> u32 {
        let users = self.allowed(|who| matches!(who, Who::User(_)));
        let groups = self.allowed(|who| matches!(who, Who::NamedGroup(_)));
        digits(
            self.common(&[Who::Owner]),
            self.common(&[Who::Group]) & users,
            self.common(&[Who::Other]) & users & groups,
        )
    }

    /// This list for a file that has another group than before. The members of
    /// the new group were other users or members of a named group, and those of
    /// the earlier group are other users now, so the new group and other users get
    /// only the permissions that all of these had.
    pub(super) fn without_group(mut self) -> Self {
        let both = self.common(&[Who::Group, Who::Other])
            & self.allowed(|who| matches!(who, Who::NamedGroup(_)));
        for entry in &mut self.0 {
            if matches!(entry.who, Who::Group | Who::Other) {
                entry.bits = both;
            }
        }
        self
    }

    /// This list with the permission to execute the file for everyone who can
    /// read it. Each entry gets only the permissions that the mask lets through,
    /// because the new mask could let others through too.
    pub(super) fn executable(self) -> Self {
        let entries = self.0.iter().map(|entry| {
            let bits = self.limited(entry);
            Entry {
                who: entry.who,
                bits: bits | (bits & READ) >> 2,
            }
        });
        Self(entries.collect())
    }

    pub(super) fn users(&self) -> impl Iterator<Item = u32> {
        self.0.iter().filter_map(|entry| match entry.who {
            Who::User(id) => Some(id),
            _ => None,
        })
    }

    /// The named groups, without the file's group.
    pub(super) fn groups(&self) -> impl Iterator<Item = u32> {
        self.0.iter().filter_map(|entry| match entry.who {
            Who::NamedGroup(id) => Some(id),
            _ => None,
        })
    }

    /// Whether `user`, a member of exactly `groups`, can read a file that has
    /// this list and the group `own`. `user` isn't the file's owner, and is
    /// `None` for somebody who isn't a named user.
    pub(super) fn lets_read(&self, user: Option<u32>, groups: &[u32], own: u32) -> bool {
        let reads = |entry: &Entry| self.limited(entry) & READ != 0;
        let named = |entry: &&Entry| matches!(entry.who, Who::User(id) if user == Some(id));
        if let Some(entry) = self.0.iter().find(named) {
            return reads(entry);
        }
        // One group with the permission is enough. The entry of the other users
        // counts only for somebody who is in no group of the list.
        let in_group = |entry: &&Entry| match entry.who {
            Who::Group => groups.contains(&own),
            Who::NamedGroup(id) => groups.contains(&id),
            _ => false,
        };
        let mut entries = self.0.iter().filter(in_group).peekable();
        if entries.peek().is_some() {
            entries.any(reads)
        } else {
            self.common(&[Who::Other]) & READ != 0
        }
    }

    fn mask(&self) -> Option<u32> {
        let mask = self.0.iter().find(|entry| entry.who == Who::Mask);
        mask.map(|entry| entry.bits)
    }

    /// The permissions of the entry that the mask lets through.
    fn limited(&self, entry: &Entry) -> u32 {
        match entry.who {
            Who::Owner | Who::Mask | Who::Other => entry.bits,
            Who::User(_) | Who::Group | Who::NamedGroup(_) => {
                entry.bits & self.mask().unwrap_or(0o7)
            }
        }
    }

    /// The permissions that every entry for which `is_meant` is true gives, and
    /// every permission when there is no such entry.
    fn allowed(&self, is_meant: impl Fn(Who) -> bool) -> u32 {
        let entries = self.0.iter().filter(|entry| is_meant(entry.who));
        entries.fold(0o7, |bits, entry| bits & self.limited(entry))
    }

    /// The permissions that the entries of all of `who` give.
    fn common(&self, who: &[Who]) -> u32 {
        self.allowed(|w| who.contains(&w))
    }
}

fn digits(owner: u32, group: u32, other: u32) -> u32 {
    owner << 6 | group << 3 | other
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list of a file with the mode `mode`, whose group's digit is the
    /// mask, with the entry `group` of the file's group and the entries `named`.
    fn list(mode: u32, group: u32, named: &[(Who, u32)]) -> List {
        let [owner, mask, other] = List::from_mode(mode).0[..] else {
            unreachable!()
        };
        let entry = |(who, bits)| Entry { who, bits };
        let users = named.iter().filter(|(who, _)| matches!(who, Who::User(_)));
        let groups = named.iter().filter(|(who, _)| !matches!(who, Who::User(_)));
        let mut all = vec![owner];
        all.extend(users.copied().map(entry));
        all.push(entry((Who::Group, group)));
        all.extend(groups.copied().map(entry));
        all.push(entry((Who::Mask, mask.bits)));
        all.push(other);
        List(all)
    }

    #[test]
    fn a_file_that_loses_its_list_has_no_new_reader() {
        let (user, group) = (Who::User(1), Who::NamedGroup(1));
        for (list, want) in [
            (List::from_mode(0o754), 0o754),
            // The mask isn't what the group can do.
            (list(0o640, 0, &[(user, 4)]), 0o600),
            (list(0o640, 4, &[(user, 4)]), 0o640),
            (list(0o640, 6, &[(user, 6)]), 0o640),
            (list(0o664, 6, &[(user, 4)]), 0o644),
            // The list keeps a user or a group out of a file that others read.
            (list(0o644, 4, &[(user, 0)]), 0o600),
            (list(0o644, 4, &[(group, 0)]), 0o640),
            (list(0o604, 4, &[(group, 4)]), 0o600),
        ] {
            assert_eq!(list.mode_alone(), want, "{list:?}");
        }
    }

    #[test]
    fn a_file_without_its_group_has_no_new_reader() {
        for (mode, want) in [
            (0o640, 0o600),
            (0o644, 0o644),
            (0o664, 0o644),
            (0o750, 0o700),
            (0o754, 0o744),
            (0o600, 0o600),
            // The members of the earlier group couldn't read the file.
            (0o604, 0o600),
        ] {
            let list = List::from_mode(mode).without_group();
            assert_eq!(list.mode(), want, "{mode:o}");
            assert_eq!(list.mode_alone(), want, "{mode:o}");
        }
        let (user, group) = (Who::User(1), Who::NamedGroup(1));
        for (before, want) in [
            (
                list(0o644, 4, &[(user, 6), (group, 4)]),
                list(0o644, 4, &[(user, 6), (group, 4)]),
            ),
            (list(0o640, 4, &[(user, 4)]), list(0o640, 0, &[(user, 4)])),
            // The mask is the limit of the earlier group too.
            (list(0o604, 4, &[(user, 4)]), list(0o600, 0, &[(user, 4)])),
            // A member of the named group can be one of the new group.
            (list(0o644, 4, &[(group, 0)]), list(0o640, 0, &[(group, 0)])),
        ] {
            assert_eq!(before.without_group(), want);
        }
    }

    #[test]
    fn only_a_reader_can_execute_an_executable_file() {
        assert_eq!(List::from_mode(0o640).executable().mode(), 0o750);
        let (reader, other) = (Who::User(1), Who::User(2));
        let before = list(0o640, 0, &[(reader, 6), (other, 1)]);
        let want = list(0o750, 0, &[(reader, 5), (other, 0)]);
        assert_eq!(before.executable(), want);
    }

    #[test]
    fn a_list_decides_who_can_read() {
        let named = [(Who::User(1), 4), (Who::NamedGroup(1), 4)];
        let some = list(0o640, 0, &named);
        let most = list(0o644, 4, &named.map(|(who, _)| (who, 0)));
        for (user, groups, in_some, in_most) in [
            (Some(1), &[][..], true, false),
            (Some(1), &[9], true, false),
            (Some(2), &[], false, true),
            (None, &[1], true, false),
            (None, &[9], false, true),
            // One of the groups is enough.
            (None, &[1, 9], true, true),
            (None, &[8], false, true),
        ] {
            let case = format!("{user:?} {groups:?}");
            assert_eq!(some.lets_read(user, groups, 9), in_some, "{case}");
            assert_eq!(most.lets_read(user, groups, 9), in_most, "{case}");
        }
    }
}
