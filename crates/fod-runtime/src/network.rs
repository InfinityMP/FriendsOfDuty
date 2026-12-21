//! The console's network services that are of no use without Sony's servers: friends, scores, messages. They answer
//! what the console does when it is signed out. Rooms and connections between players are in `rooms`.

use crate::machine::Call;

/// "Not signed in", as the console's service says it.
const SIGNED_OUT: u64 = 0x8002_AA0C;

/// Voices are not carried yet. The game asks for them in every room, and goes on without.
const NO_VOICES: u64 = 0x8002_B702;
const NO_VOICES_BEGUN: u64 = 0x8002_B703;

pub const LIST: &[(&str, Call)] = &[
    ("sceNpInit", |_| 0),
    ("sceNp2Init", |_| 0),
    ("sceNpDrmIsAvailable", |_| 0), // the exporter opened the game with the player's own licence
    ("sceNpDrmVerifyUpgradeLicense", |_| 0),
    // How the game becomes its other half, the single player, which is not here.
    ("sceNpDrmProcessExitSpawn2", |_| crate::report::end(0)),
    ("sceNpManagerRegisterCallback", |_| 0),
    ("sceNpManagerUnregisterCallback", |_| 0),
    ("sceNpBasicRegisterContextSensitiveHandler", |_| 0),
    ("sceNpBasicUnregisterHandler", |_| 0),
    ("sceNpBasicGetEvent", |_| 0x8002_A66A), // no event
    ("sceNpBasicSetPresenceDetails", |_| 0),
    ("sceNpCustomMenuRegisterActions", |_| 0),
    ("sceNpCustomMenuActionSetActivation", |_| 0),
    ("sceNpCustomMenuRegisterExceptionList", |_| 0),
    ("sceNpScoreInit", |_| 0),
    ("sceNpScoreTerm", |_| 0),
    ("sceNpScoreCreateTitleCtx", |_| SIGNED_OUT),
    ("sceNpBasicAddPlayersHistoryAsync", |_| SIGNED_OUT),
    ("sceNpBasicGetFriendListEntry", |_| SIGNED_OUT),
    ("sceNpBasicGetFriendListEntryCount", |_| SIGNED_OUT),
    ("sceNpBasicRecvMessageAttachmentLoad", |_| SIGNED_OUT),
    ("sceNpScoreCreateTransactionCtx", |_| SIGNED_OUT),
    ("sceNpScoreDestroyTitleCtx", |_| SIGNED_OUT),
    ("sceNpScoreDestroyTransactionCtx", |_| SIGNED_OUT),
    ("sceNpScoreGetRankingByNpIdAsync", |_| SIGNED_OUT),
    ("sceNpScoreGetRankingByRangeAsync", |_| SIGNED_OUT),
    ("sceNpScorePollAsync", |_| SIGNED_OUT),
    ("sceNpScoreRecordScoreAsync", |_| SIGNED_OUT),
    ("sceNpScoreSetTimeout", |_| SIGNED_OUT),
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
