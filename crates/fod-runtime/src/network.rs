//! The console's network services other than rooms: friends, leaderboards, invitations. Without a plugin that brings
//! them (`fod_net::provider`) they answer what the console does when it is signed out. Rooms and connections between
//! players are in `rooms`.

use crate::guest::{bytes, give, read, write};
use crate::kernel::lock;
use crate::libraries::later;
use crate::machine::{self, Call};
use crate::syscalls::a;
use fod_net::provider::{GAME_INFO, Provider, ScoreAnswer, ScoreAsk, ScoreRow};
use fod_ppu::cpu::Cpu;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// "Not signed in", as the console's service says it.
const SIGNED_OUT: u64 = 0x8002_AA0C;
/// A transaction of the leaderboards that is not there.
const NO_TRANSACTION: u64 = 0x8002_A10B;
/// Too many transactions at once.
const TOO_MANY: u64 = 0x8002_A10D;
/// Asked with a place of the wrong size.
const BAD_SIZE: u64 = 0x8002_A104;

/// Voices are not carried yet. The game asks for them in every room, and goes on without.
const NO_VOICES: u64 = 0x8002_B702;
const NO_VOICES_BEGUN: u64 = 0x8002_B703;

/// The event of the console's friends service that says the invitation screen closed.
const INVITATION_SENT: u64 = 13;

/// The sizes of the console's own records.
const NP_ID: usize = 36;
const RANK_DATA: usize = 128;
const PLAYER_RANK_DATA: usize = 136;
const COMMENT: usize = 64;
/// The longest name an NP id holds.
const NP_NAME: usize = 16;
/// The console's clock for a record: microseconds since the year 1.
const YEAR_ONE_TO_1970: u64 = 62_135_596_800_000_000;

/// Where the game wants the answer of a leaderboard request.
#[derive(Clone, Copy)]
struct Places {
    rank: u32,
    rank_size: u32,
    comment: u32,
    comment_size: u32,
    info: u32,
    info_size: u32,
    count: u32,
    last_sort: u32,
    total: u32,
}

enum Out {
    Record { temporary_rank: u32 },
    Range(Places),
    Players(Places),
}

enum Transaction {
    Ready,
    Waiting(u32, Out),
    Done(u64),
}

#[derive(Default)]
struct State {
    /// The game's function for news of the friends service, and its word.
    on_basic: (u32, u64),
    friends: Vec<String>,
    transactions: HashMap<u32, Transaction>,
    next: u32,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(lock(&STATE).get_or_insert_default())
}

fn provider() -> Option<&'static Arc<dyn Provider>> {
    crate::rooms::provider()
}

/// Argument `n` of a call of the game's, past the eight in registers: they are on the caller's stack.
fn arg(c: &Cpu, n: usize) -> u32 {
    if n < 8 { a(c, n) } else { read((c.gpr[1] as u32).wrapping_add(48 + 8 * n as u32 + 4)) }
}

/// The name an NP id holds.
fn name_in(id: u32) -> String {
    String::from_utf8_lossy(bytes(id, NP_NAME)).trim_end_matches('\0').into()
}

/// An NP id for a name: its first 16 characters, as the console's ids are no longer.
fn write_id(at: u32, name: &str) {
    let id = bytes(at, NP_ID);
    id.fill(0);
    let n = name.len().min(NP_NAME);
    id[..n].copy_from_slice(&name.as_bytes()[..n]);
}

fn register_basic(c: &mut Cpu) -> u64 {
    state(|s| s.on_basic = (a(c, 1), c.gpr[5]));
    0
}

fn friend_count(c: &mut Cpu) -> u64 {
    let Some(friends) = provider().and_then(|p| p.friends()) else { return SIGNED_OUT };
    let count = friends.len().min(100) as u32;
    state(|s| s.friends = friends);
    give(a(c, 0), count);
    0
}

fn friend_entry(c: &mut Cpu) -> u64 {
    let (index, to) = (a(c, 0) as usize, a(c, 1));
    let Some(name) = state(|s| s.friends.get(index).cloned()) else { return SIGNED_OUT };
    if to != 0 {
        write_id(to, &name);
    }
    0
}

/// The game opens the console's screen for inviting friends into its room. With a provider that shows its own, the
/// game is told at once that the screen closed: what the provider shows lies over the game's menus.
fn invite(_: &mut Cpu) -> u64 {
    if !provider().is_some_and(|p| p.invite()) {
        return SIGNED_OUT;
    }
    let to = state(|s| s.on_basic);
    if to.0 != 0 {
        later(move |c| {
            machine::call(c, to.0, &[INVITATION_SENT, 0, 0, to.1]);
        });
    }
    0
}

fn title(_: &mut Cpu) -> u64 {
    if provider().is_some() { 1 } else { SIGNED_OUT }
}

fn transaction(_: &mut Cpu) -> u64 {
    if provider().is_none() {
        return SIGNED_OUT;
    }
    state(|s| {
        if s.transactions.len() >= 32 {
            return TOO_MANY;
        }
        s.next = s.next % 0x7FFF + 1;
        s.transactions.insert(s.next, Transaction::Ready);
        s.next.into()
    })
}

fn end_transaction(c: &mut Cpu) -> u64 {
    let gone = state(|s| s.transactions.remove(&a(c, 0)));
    if gone.is_some() { 0 } else { NO_TRANSACTION }
}

/// Starts a request on a transaction: its answer is taken by `poll`.
fn begin(id: u32, ask: ScoreAsk, out: Out) -> u64 {
    if !state(|s| matches!(s.transactions.get(&id), Some(Transaction::Ready))) {
        return NO_TRANSACTION;
    }
    let ticket = provider().and_then(|p| p.score(ask));
    let now = match ticket {
        Some(t) => Transaction::Waiting(t, out),
        None => Transaction::Done(SIGNED_OUT),
    };
    state(|s| s.transactions.insert(id, now));
    0
}

fn record(c: &mut Cpu) -> u64 {
    let (id, board, score) = (a(c, 0), a(c, 1), c.gpr[5] as i64);
    let info = match a(c, 4) {
        0 => Vec::new(),
        at => bytes(at, GAME_INFO).to_vec(),
    };
    begin(id, ScoreAsk::Record { board, score, info }, Out::Record { temporary_rank: a(c, 5) })
}

fn range(c: &mut Cpu) -> u64 {
    let (id, board, first) = (a(c, 0), a(c, 1), a(c, 2));
    let places = Places {
        rank: a(c, 3),
        rank_size: a(c, 4),
        comment: a(c, 5),
        comment_size: a(c, 6),
        info: a(c, 7),
        info_size: arg(c, 8),
        count: arg(c, 9),
        last_sort: arg(c, 10),
        total: arg(c, 11),
    };
    if places.count == 0 || places.rank_size < places.count * RANK_DATA as u32 {
        return BAD_SIZE;
    }
    begin(id, ScoreAsk::Range { board, first: first.max(1), count: places.count }, Out::Range(places))
}

fn players(c: &mut Cpu) -> u64 {
    let (id, board, ids, ids_size) = (a(c, 0), a(c, 1), a(c, 2), a(c, 3));
    let places = Places {
        rank: a(c, 4),
        rank_size: a(c, 5),
        comment: a(c, 6),
        comment_size: a(c, 7),
        info: arg(c, 8),
        info_size: arg(c, 9),
        count: arg(c, 10),
        last_sort: arg(c, 11),
        total: arg(c, 12),
    };
    let count = places.count;
    if count == 0 || ids_size < count * NP_ID as u32 || places.rank_size < count * PLAYER_RANK_DATA as u32 {
        return BAD_SIZE;
    }
    let names = (0..count).map(|n| name_in(ids + n * NP_ID as u32)).collect();
    begin(id, ScoreAsk::Players { board, names }, Out::Players(places))
}

/// Writes a row as the console's record of a rank.
fn write_row(at: u32, row: &ScoreRow) {
    let r = bytes(at, RANK_DATA);
    r.fill(0);
    write_id(at, &row.name);
    let name = row.name.as_bytes();
    let n = name.len().min(48);
    r[36..36 + n].copy_from_slice(&name[..n]);
    write(at + 92, row.place);
    write(at + 96, row.rank);
    write(at + 100, row.rank);
    write(at + 104, u32::from(!row.info.is_empty()));
    write(at + 112, row.score as u64);
    write(at + 120, YEAR_ONE_TO_1970 + row.at * 1000);
}

/// What the game keeps beside a score, and an empty comment, in the n-th place of each.
fn write_extras(p: &Places, n: u32, row: Option<&ScoreRow>) {
    if p.comment != 0 && (n + 1) * COMMENT as u32 <= p.comment_size {
        bytes(p.comment + n * COMMENT as u32, COMMENT).fill(0);
    }
    if p.info != 0 && (n + 1) * GAME_INFO as u32 <= p.info_size {
        let info = bytes(p.info + n * GAME_INFO as u32, GAME_INFO);
        info.fill(0);
        if let Some(r) = row {
            let k = r.info.len().min(GAME_INFO);
            info[..k].copy_from_slice(&r.info[..k]);
        }
    }
}

/// Puts an answer where the game wanted it, and gives what the request itself answers.
fn deliver(out: Out, answer: ScoreAnswer) -> u64 {
    let since_1970 = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64);
    let now = YEAR_ONE_TO_1970 + since_1970;
    match (out, answer) {
        (_, ScoreAnswer::Failed) => SIGNED_OUT,
        (Out::Record { temporary_rank }, ScoreAnswer::Recorded { rank }) => {
            give(temporary_rank, rank);
            0
        }
        (Out::Range(p), ScoreAnswer::Rows { rows, total }) => {
            let rows: Vec<ScoreRow> = rows.into_iter().flatten().take(p.count as usize).collect();
            for (n, row) in rows.iter().enumerate() {
                write_row(p.rank + n as u32 * RANK_DATA as u32, row);
                write_extras(&p, n as u32, Some(row));
            }
            give(p.last_sort, now);
            give(p.total, total);
            rows.len() as u64
        }
        (Out::Players(p), ScoreAnswer::Rows { rows, total }) => {
            for n in 0..p.count {
                let at = p.rank + n * PLAYER_RANK_DATA as u32;
                bytes(at, PLAYER_RANK_DATA).fill(0);
                let row = rows.get(n as usize).cloned().flatten();
                if let Some(r) = &row {
                    write(at, 1u32);
                    write_row(at + 8, r);
                }
                write_extras(&p, n, row.as_ref());
            }
            give(p.last_sort, now);
            give(p.total, total);
            // Not a count, as for a range: the game takes anything else for an error.
            0
        }
        // An answer of another kind than asked: the provider's mistake.
        _ => SIGNED_OUT,
    }
}

/// 0 and the request's own answer once it is done, 1 while it is not.
fn poll(c: &mut Cpu) -> u64 {
    let (id, result) = (a(c, 0), a(c, 1));
    let Some(now) = state(|s| s.transactions.remove(&id)) else { return NO_TRANSACTION };
    let done = match now {
        Transaction::Ready => {
            // Nothing was asked on it.
            state(|s| s.transactions.insert(id, Transaction::Ready));
            return NO_TRANSACTION;
        }
        Transaction::Done(r) => r,
        Transaction::Waiting(ticket, out) => match provider().and_then(|p| p.scored(ticket)) {
            Some(answer) => deliver(out, answer),
            None => {
                state(|s| s.transactions.insert(id, Transaction::Waiting(ticket, out)));
                return 1;
            }
        },
    };
    state(|s| s.transactions.insert(id, Transaction::Ready));
    give(result, done as u32);
    0
}

pub const LIST: &[(&str, Call)] = &[
    ("sceNpInit", |_| 0),
    ("sceNp2Init", |_| 0),
    ("sceNpDrmIsAvailable", |_| 0), // the exporter opened the game with the player's own licence
    ("sceNpDrmVerifyUpgradeLicense", |_| 0),
    // How the game becomes its other half, the single player, which is not here.
    ("sceNpDrmProcessExitSpawn2", |_| crate::report::end(0)),
    ("sceNpManagerRegisterCallback", |_| 0),
    ("sceNpManagerUnregisterCallback", |_| 0),
    ("sceNpBasicRegisterContextSensitiveHandler", register_basic),
    ("sceNpBasicUnregisterHandler", |_| {
        state(|s| s.on_basic = (0, 0));
        0
    }),
    ("sceNpBasicGetEvent", |_| 0x8002_A66A), // no event
    ("sceNpBasicSetPresenceDetails", |_| 0),
    ("sceNpBasicSendMessageGui", invite),
    ("sceNpCustomMenuRegisterActions", |_| 0),
    ("sceNpCustomMenuActionSetActivation", |_| 0),
    ("sceNpCustomMenuRegisterExceptionList", |_| 0),
    ("sceNpScoreInit", |_| 0),
    ("sceNpScoreTerm", |_| 0),
    ("sceNpScoreCreateTitleCtx", title),
    ("sceNpBasicAddPlayersHistoryAsync", |_| SIGNED_OUT),
    ("sceNpBasicGetFriendListEntry", friend_entry),
    ("sceNpBasicGetFriendListEntryCount", friend_count),
    ("sceNpBasicRecvMessageAttachmentLoad", |_| SIGNED_OUT),
    ("sceNpScoreCreateTransactionCtx", transaction),
    ("sceNpScoreDestroyTitleCtx", |_| 0),
    ("sceNpScoreDestroyTransactionCtx", end_transaction),
    ("sceNpScoreGetRankingByNpIdAsync", players),
    ("sceNpScoreGetRankingByRangeAsync", range),
    ("sceNpScorePollAsync", poll),
    ("sceNpScoreRecordScoreAsync", record),
    ("sceNpScoreSetTimeout", |_| 0),
    ("sys_net_initialize_network_ex", |_| 0),
    ("sys_net_finalize_network", |_| 0),
    ("cellNetCtlInit", |_| 0),
    ("cellNetCtlTerm", |_| 0),
    ("cellSysutilAvc2InitParam", |_| NO_VOICES),
    ("cellSysutilAvc2SetStreamingTarget", |_| NO_VOICES_BEGUN),
    ("cellSysutilAvc2StopStreaming", |_| NO_VOICES_BEGUN),
    ("cellSysutilAvc2LeaveChat", |_| NO_VOICES_BEGUN),
    ("cellSysutilAvc2Unload", |_| NO_VOICES_BEGUN),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_of_a_record_starts_in_the_year_one() {
        // 1970-01-01 is 719162 days after 0001-01-01.
        assert_eq!(YEAR_ONE_TO_1970, 719_162 * 86_400 * 1_000_000);
    }
}
