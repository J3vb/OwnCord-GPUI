//! A server frame of any type, read the way the session reads it. A type the
//! protocol adds has to be named here, or this does not compile.
#![no_main]

use libfuzzer_sys::fuzz_target;
use owncord_proto::payloads as p;
use owncord_proto::{Envelope, ServerMsgType as T};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(env) = Envelope::parse(text) else {
        return;
    };
    let Some(kind) = T::from_wire(env.kind) else {
        return;
    };
    let _ = match kind {
        T::AuthOk => env.decode::<p::AuthOk>().map(drop),
        T::AuthError => env.decode::<p::AuthError>().map(drop),
        T::Ready => env.decode::<p::Ready>().map(drop),
        T::ChatMessage => env.decode::<p::ChatMessage>().map(drop),
        T::ChatSendOk => env.decode::<p::ChatSendOk>().map(drop),
        T::Error => env.decode::<p::ErrorFrame>().map(drop),
        T::Pong => env.decode::<p::Pong>().map(drop),
        T::ServerRestart => env.decode::<p::ServerRestart>().map(drop),
        T::ChatEdited => env.decode::<p::ChatEdited>().map(drop),
        T::ChatDeleted => env.decode::<p::ChatDeleted>().map(drop),
        T::ChatBulkDeleted => env.decode::<p::ChatBulkDeleted>().map(drop),
        T::ChatPinned => env.decode::<p::ChatPinned>().map(drop),
        T::ThreadCreateOk => env.decode::<p::ThreadCreateOk>().map(drop),
        T::ThreadUpdateOk => env.decode::<p::ThreadUpdateOk>().map(drop),
        T::ThreadFollowOk => env.decode::<p::ThreadFollowOk>().map(drop),
        T::ThreadFollowUpdate => env.decode::<p::ThreadFollowUpdate>().map(drop),
        T::ThreadChanged => env.decode::<p::ThreadChanged>().map(drop),
        T::ThreadDeleted => env.decode::<p::ThreadDeleted>().map(drop),
        T::ReactionUpdate => env.decode::<p::ReactionUpdate>().map(drop),
        T::MessageLinkPreviews => env.decode::<p::MessageLinkPreviews>().map(drop),
        T::ChannelCreate => env.decode::<p::ChannelCreate>().map(drop),
        T::ChannelUpdate => env.decode::<p::ChannelUpdate>().map(drop),
        T::ChannelDelete => env.decode::<p::ChannelDelete>().map(drop),
        T::VoiceToken => env.decode::<p::VoiceTokenFrame>().map(drop),
        T::VoiceState => env.decode::<p::VoiceStateFrame>().map(drop),
        T::VoiceLeave => env.decode::<p::VoiceLeft>().map(drop),
        T::VoiceMoved => env.decode::<p::VoiceMoved>().map(drop),
        T::VoiceDisconnected => env.decode::<p::VoiceDisconnected>().map(drop),
        T::VoiceSpeaking => env.decode::<p::VoiceSpeaking>().map(drop),
        T::VoiceConfig => env.decode::<p::VoiceConfig>().map(drop),
        T::VoiceE2eeAnnounce => env.decode::<p::VoiceE2eeAnnounceIn>().map(drop),
        T::VoiceE2eeOffer => env.decode::<p::VoiceE2eeOfferIn>().map(drop),
        T::VoiceRoster => env.decode::<p::VoiceRosterFrame>().map(drop),
        T::VoiceChannelSession => env.decode::<p::VoiceChannelSession>().map(drop),
        T::VoiceRoomWarning => env.decode::<p::VoiceRoomWarning>().map(drop),
        T::CallIncoming => env.decode::<p::CallIncoming>().map(drop),
        T::CallDeclined => env.decode::<p::CallDeclined>().map(drop),
        T::MemberJoin => env.decode::<p::MemberJoin>().map(drop),
        T::MemberUpdate => env.decode::<p::MemberUpdate>().map(drop),
        T::MemberUpdateBatch => env.decode::<p::MemberUpdateBatch>().map(drop),
        T::UserUpdate => env.decode::<p::UserUpdate>().map(drop),
        T::MemberBan => env.decode::<p::MemberBan>().map(drop),
        T::RolesUpdate => env.decode::<p::RolesUpdate>().map(drop),
        T::MemberTimeouts => env.decode::<p::MemberTimeouts>().map(drop),
        T::ReadState => env.decode::<p::ReadState>().map(drop),
        T::MentionCount => env.decode::<p::MentionCount>().map(drop),
        T::ChannelActivity => env.decode::<p::ChannelActivity>().map(drop),
        T::Presence => env.decode::<p::Presence>().map(drop),
        T::PresenceBatch => env.decode::<p::PresenceBatch>().map(drop),
        T::Typing => env.decode::<p::Typing>().map(drop),
        T::DmChannelOpen => env.decode::<p::DmChannelOpen>().map(drop),
        T::DmChannelClose => env.decode::<p::DmChannelClose>().map(drop),
        T::DmRequest => env.decode::<p::DmRequest>().map(drop),
        T::SidebarPinsUpdate => env.decode::<p::SidebarPinsUpdate>().map(drop),
        T::SidebarPinOk => env.decode::<p::SidebarPinOk>().map(drop),
        T::ChannelCategories => env.decode::<p::ChannelCategories>().map(drop),
        T::NsfwAck => env.decode::<p::NsfwAck>().map(drop),
        T::EmojiUpdate => env.decode::<p::EmojiUpdate>().map(drop),
        T::StickerUpdate => env.decode::<p::StickerUpdate>().map(drop),
        T::UploadPolicy => env.decode::<p::UploadPolicyUpdate>().map(drop),
        T::ServerSettings => env.decode::<p::ServerSettingsUpdate>().map(drop),
        T::GameActivityPolicy => env.decode::<p::GameActivityPolicy>().map(drop),
        T::VideoBitrateCap => env.decode::<p::VideoBitrateCap>().map(drop),
        T::NotificationDefault => env.decode::<p::NotificationDefault>().map(drop),
        T::VoiceTextChat => env.decode::<p::VoiceTextChat>().map(drop),
        T::PollCreateOk => env.decode::<p::PollCreateOk>().map(drop),
        T::PollVoteOk => env.decode::<p::PollVoteOk>().map(drop),
        T::PollEndOk => env.decode::<p::PollEndOk>().map(drop),
        T::PollUpdate => env.decode::<p::PollUpdate>().map(drop),
        T::ModQueue => env.decode::<p::ModQueue>().map(drop),
        T::ModAction => env.decode::<p::ModAction>().map(drop),
        T::AppealStatus => env.decode::<p::AppealStatus>().map(drop),
        T::JoinAlarm => env.decode::<p::JoinAlarm>().map(drop),
        T::CommandReply => env.decode::<p::CommandReply>().map(drop),
        T::PluginBroadcast => env.decode::<p::PluginBroadcast>().map(drop),
        T::ChatForwardOk => env.decode::<p::ChatForwardOk>().map(drop),
        T::ForumPostCreateOk => env.decode::<p::ForumPostCreateOk>().map(drop),
        T::VoiceWatching => env.decode::<p::VoiceWatching>().map(drop),
    };
});
