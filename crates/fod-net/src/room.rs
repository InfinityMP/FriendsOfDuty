//! A room: the place where players gather before a match and stay during it. The one who made it keeps it.

use crate::bytes::{Reader, Writer};

/// Longest name of a player.
pub const NAME: usize = 16;
/// More than the game ever makes; a larger one is refused.
const ATTRIBUTE: usize = 512;

/// A few bytes the game gives a meaning to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub id: u16,
    pub data: Vec<u8>,
}

/// Places in a room set apart, for friends for example.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub label: Option<[u8; 8]>,
    pub slots: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub max: u32,
    pub flags: u32,
    pub groups: Vec<Group>,
    /// Only for those inside.
    pub internal: Vec<Attribute>,
    /// For those who look for a room: numbers to search by, and more to show.
    pub numbers: Vec<(u16, u32)>,
    pub external: Vec<Attribute>,
}

/// In `Settings::flags`: nobody more may enter; there is no place; it is not to be found.
pub const CLOSED: u32 = 0x4000_0000;
pub const FULL: u32 = 0x2000_0000;
pub const HIDDEN: u32 = 0x1000_0000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub id: u16,
    pub name: String,
    pub team: u8,
    /// Which of the room's groups, counted from 0.
    pub group: u8,
    pub flags: u32,
    pub attributes: Vec<Attribute>,
    /// Microseconds since 1970.
    pub since: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Room {
    pub id: u64,
    pub settings: Settings,
    pub owner: u16,
    /// In the order they came.
    pub members: Vec<Member>,
}

/// What others see of a room they are not in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    pub id: u64,
    pub owner: String,
    pub max: u32,
    pub flags: u32,
    pub players: u16,
    /// Each with how many are in it.
    pub groups: Vec<(Group, u32)>,
    pub numbers: Vec<(u16, u32)>,
    pub external: Vec<Attribute>,
}

/// Puts `new` over what is there, by number.
pub fn change(old: &mut Vec<Attribute>, new: &[Attribute]) {
    for n in new {
        match old.iter_mut().find(|o| o.id == n.id) {
            Some(o) => o.data.clone_from(&n.data),
            None => old.push(n.clone()),
        }
    }
}

/// A name as the console allows it, or none.
pub fn name(text: &str) -> Option<String> {
    let fine = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    ((3..=NAME).contains(&text.len()) && text.bytes().all(fine)).then(|| text.into())
}

impl Room {
    pub fn member(&self, id: u16) -> Option<&Member> {
        self.members.iter().find(|m| m.id == id)
    }

    pub fn in_group(&self, group: usize) -> u32 {
        self.members.iter().filter(|m| usize::from(m.group) == group).count() as u32
    }

    /// The group a newcomer goes to: the one they name, if it has a place.
    pub fn place(&self, label: Option<[u8; 8]>) -> Option<u8> {
        if self.members.len() as u32 >= self.settings.max || self.settings.flags & CLOSED != 0 {
            return None;
        }
        if self.settings.groups.is_empty() {
            return Some(0);
        }
        let fits = |(n, g): &(usize, &Group)| {
            (label.is_none() || g.label.is_none() || g.label == label) && self.in_group(*n) < g.slots
        };
        self.settings.groups.iter().enumerate().find(fits).map(|(n, _)| n as u8)
    }

    pub fn listing(&self) -> Listing {
        let s = &self.settings;
        let full = if self.members.len() as u32 >= s.max { FULL } else { 0 };
        Listing {
            id: self.id,
            owner: self.member(self.owner).map(|m| m.name.clone()).unwrap_or_default(),
            max: s.max,
            flags: s.flags | full,
            players: self.members.len() as u16,
            groups: s.groups.iter().enumerate().map(|(n, g)| (g.clone(), self.in_group(n))).collect(),
            numbers: s.numbers.clone(),
            external: s.external.clone(),
        }
    }
}

pub trait Wire: Sized {
    fn put(&self, w: &mut Writer);
    fn get(r: &mut Reader) -> Option<Self>;
}

impl Wire for Attribute {
    fn put(&self, w: &mut Writer) {
        w.u16(self.id).bytes(&self.data);
    }
    fn get(r: &mut Reader) -> Option<Self> {
        Some(Self { id: r.u16()?, data: r.bytes().filter(|d| d.len() <= ATTRIBUTE)? })
    }
}

impl Wire for Group {
    fn put(&self, w: &mut Writer) {
        w.u8(self.label.is_some().into()).u32(self.slots);
        w.0.extend(self.label.unwrap_or_default());
    }
    fn get(r: &mut Reader) -> Option<Self> {
        let (has, slots) = (r.u8()? != 0, r.u32()?);
        let label = r.take(8)?.try_into().ok()?;
        Some(Self { label: has.then_some(label), slots })
    }
}

pub fn put_name(w: &mut Writer, name: &str) {
    w.bytes(name.as_bytes());
}

pub fn get_name(r: &mut Reader) -> Option<String> {
    name(std::str::from_utf8(&r.bytes()?).ok()?)
}

fn put_number(w: &mut Writer, n: &(u16, u32)) {
    w.u16(n.0).u32(n.1);
}

fn get_number(r: &mut Reader) -> Option<(u16, u32)> {
    Some((r.u16()?, r.u32()?))
}

impl Wire for Settings {
    fn put(&self, w: &mut Writer) {
        w.u32(self.max).u32(self.flags).list(&self.groups, |w, g| g.put(w)).list(&self.internal, |w, a| a.put(w));
        w.list(&self.numbers, put_number).list(&self.external, |w, a| a.put(w));
    }
    fn get(r: &mut Reader) -> Option<Self> {
        Some(Self {
            max: r.u32()?,
            flags: r.u32()?,
            groups: r.list(Group::get)?,
            internal: r.list(Attribute::get)?,
            numbers: r.list(get_number)?,
            external: r.list(Attribute::get)?,
        })
    }
}

impl Wire for Member {
    fn put(&self, w: &mut Writer) {
        w.u16(self.id);
        put_name(w, &self.name);
        w.u8(self.team).u8(self.group).u32(self.flags).u64(self.since).list(&self.attributes, |w, a| a.put(w));
    }
    fn get(r: &mut Reader) -> Option<Self> {
        Some(Self {
            id: r.u16()?,
            name: get_name(r)?,
            team: r.u8()?,
            group: r.u8()?,
            flags: r.u32()?,
            since: r.u64()?,
            attributes: r.list(Attribute::get)?,
        })
    }
}

impl Wire for Room {
    fn put(&self, w: &mut Writer) {
        w.u64(self.id).u16(self.owner);
        self.settings.put(w);
        w.list(&self.members, |w, m| m.put(w));
    }
    fn get(r: &mut Reader) -> Option<Self> {
        let (id, owner) = (r.u64()?, r.u16()?);
        let room = Self { id, owner, settings: Settings::get(r)?, members: r.list(Member::get)? };
        room.member(owner)?;
        Some(room)
    }
}

impl Wire for Listing {
    fn put(&self, w: &mut Writer) {
        w.u64(self.id);
        put_name(w, &self.owner);
        w.u32(self.max).u32(self.flags).u16(self.players);
        self.put_rest(w);
    }
    fn get(r: &mut Reader) -> Option<Self> {
        let (id, owner, max, flags, players) = (r.u64()?, get_name(r)?, r.u32()?, r.u32()?, r.u16()?);
        Self::get_rest(r, id, owner, max, flags, players)
    }
}

impl Listing {
    fn put_rest(&self, w: &mut Writer) {
        w.list(&self.groups, |w, g| {
            g.0.put(w);
            w.u32(g.1);
        });
        w.list(&self.numbers, put_number).list(&self.external, |w, a| a.put(w));
    }

    fn get_rest(r: &mut Reader, id: u64, owner: String, max: u32, flags: u32, players: u16) -> Option<Self> {
        let groups = r.list(|r| Some((Group::get(r)?, r.u32()?)))?;
        let (numbers, external) = (r.list(get_number)?, r.list(Attribute::get)?);
        Some(Self { id, owner, max, flags, players, groups, numbers, external })
    }

    /// What the game wrote about the room for those outside, without its number, keeper, places and flags: for a
    /// provider to carry as it is, beside those.
    pub fn rest(&self) -> Vec<u8> {
        let mut w = Writer(Vec::new());
        self.put_rest(&mut w);
        w.0
    }

    /// A room a provider found, from what it carried. None if `rest` is not what [`Listing::rest`] made.
    pub fn with_rest(id: u64, owner: &str, max: u32, flags: u32, players: u16, rest: &[u8]) -> Option<Self> {
        let mut r = Reader(rest);
        let listing = Self::get_rest(&mut r, id, name(owner)?, max, flags, players)?;
        r.end()?;
        Some(listing)
    }
}
