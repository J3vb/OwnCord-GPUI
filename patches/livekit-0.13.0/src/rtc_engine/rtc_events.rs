// Modified for OwnCord-GPUI: no data packets are taken. See patches/README.md.
// Copyright 2025 LiveKit, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use libwebrtc::{self as rtc, prelude::*};
use livekit_protocol as proto;
use tokio::sync::mpsc;

use super::peer_transport::PeerTransport;
use crate::{
    e2ee::manager::{E2eeManager, ReceiverCryptor},
    rtc_engine::{
        peer_transport::OnOfferCreated,
        rtc_session::{LOSSY_DC_LABEL, RELIABLE_DC_LABEL},
    },
    DataPacketKind,
};

// OWNCORD-PATCH: not in upstream (patches/README.md, D-501).
/// Whether messages on the data channels are read. OwnCord sends none, and without a handler
/// the data channel drops them as they arrive: nothing is copied, collected or inflated.
/// Covers every kind of packet (user data, streams, RPC, chat, transcription, data tracks).
pub(crate) const TAKES_DATA: bool = false;

pub type RtcEmitter = mpsc::UnboundedSender<RtcEvent>;
pub type RtcEvents = mpsc::UnboundedReceiver<RtcEvent>;

#[derive(Debug)]
pub enum RtcEvent {
    IceCandidate {
        ice_candidate: IceCandidate,
        target: proto::SignalTarget,
    },
    ConnectionChange {
        state: PeerConnectionState,
        target: proto::SignalTarget,
    },
    DataChannel {
        data_channel: DataChannel,
        target: proto::SignalTarget,
    },
    // TODO (theomonnom): Move Offer to PeerTransport
    Offer {
        offer: SessionDescription,
        target: proto::SignalTarget,
    },
    Track {
        streams: Vec<MediaStream>,
        track: MediaStreamTrack,
        transceiver: RtpTransceiver,
        // OWNCORD-PATCH: not in upstream (patches/README.md, D-501), as all about it below.
        cryptor: Option<ReceiverCryptor>,
        target: proto::SignalTarget,
    },
    Data {
        data: Vec<u8>,
        binary: bool,
        kind: DataPacketKind,
    },
    DataChannelBufferedAmountChange {
        sent: u64,
        kind: DataPacketKind,
    },
}

/// Handlers used to forward events to a channel
/// Every callback here is called on the signaling thread

fn on_connection_state_change(
    target: proto::SignalTarget,
    emitter: RtcEmitter,
) -> rtc::peer_connection::OnConnectionChange {
    Box::new(move |state| {
        let _ = emitter.send(RtcEvent::ConnectionChange { state, target });
    })
}

fn on_ice_candidate(
    target: proto::SignalTarget,
    emitter: RtcEmitter,
) -> rtc::peer_connection::OnIceCandidate {
    Box::new(move |ice_candidate| {
        let _ = emitter.send(RtcEvent::IceCandidate { ice_candidate, target });
    })
}

fn on_offer(target: proto::SignalTarget, emitter: RtcEmitter) -> OnOfferCreated {
    Box::new(move |offer| {
        let _ = emitter.send(RtcEvent::Offer { offer, target });
    })
}

fn on_data_channel(
    target: proto::SignalTarget,
    emitter: RtcEmitter,
) -> rtc::peer_connection::OnDataChannel {
    Box::new(move |data_channel| {
        match data_channel.label().as_str() {
            _ if !TAKES_DATA => {}
            RELIABLE_DC_LABEL => {
                data_channel.on_message(Some(on_message(emitter.clone(), DataPacketKind::Reliable)))
            }
            LOSSY_DC_LABEL => {
                data_channel.on_message(Some(on_message(emitter.clone(), DataPacketKind::Lossy)))
            }
            _ => {}
        }
        let _ = emitter.send(RtcEvent::DataChannel { data_channel, target });
    })
}

fn on_track(
    target: proto::SignalTarget,
    emitter: RtcEmitter,
    e2ee: Option<E2eeManager>,
) -> rtc::peer_connection::OnTrack {
    Box::new(move |event| {
        // Now, not when the event is looked at: packets may come in before that.
        let cryptor = e2ee.as_ref().and_then(|e2ee| e2ee.on_receiver(event.receiver));
        let _ = emitter.send(RtcEvent::Track {
            streams: event.streams,
            track: event.track,
            transceiver: event.transceiver,
            cryptor,
            target,
        });
    })
}

fn on_ice_candidate_error(
    _target: proto::SignalTarget,
    _emitter: RtcEmitter,
) -> rtc::peer_connection::OnIceCandidateError {
    Box::new(move |ice_error| {
        log::debug!("{:?}", ice_error);
    })
}

pub fn forward_pc_events(
    transport: &mut PeerTransport,
    rtc_emitter: RtcEmitter,
    e2ee: Option<E2eeManager>,
) {
    let signal_target = transport.signal_target();
    transport
        .peer_connection()
        .on_ice_candidate(Some(on_ice_candidate(signal_target, rtc_emitter.clone())));

    transport
        .peer_connection()
        .on_data_channel(Some(on_data_channel(signal_target, rtc_emitter.clone())));

    transport.peer_connection().on_track(Some(on_track(signal_target, rtc_emitter.clone(), e2ee)));

    transport.peer_connection().on_connection_state_change(Some(on_connection_state_change(
        signal_target,
        rtc_emitter.clone(),
    )));

    transport
        .peer_connection()
        .on_ice_candidate_error(Some(on_ice_candidate_error(signal_target, rtc_emitter.clone())));

    transport.on_offer(Some(on_offer(signal_target, rtc_emitter)));
}

fn on_message(emitter: RtcEmitter, kind: DataPacketKind) -> rtc::data_channel::OnMessage {
    Box::new(move |buffer| {
        let _ = emitter.send(RtcEvent::Data {
            data: buffer.data.to_vec(),
            binary: buffer.binary,
            kind,
        });
    })
}

fn on_buffered_amount_change(
    emitter: RtcEmitter,
    kind: DataPacketKind,
) -> rtc::data_channel::OnBufferedAmountChange {
    Box::new(move |sent| {
        let _ = emitter.send(RtcEvent::DataChannelBufferedAmountChange { sent, kind });
    })
}

pub fn forward_dc_events(dc: &mut DataChannel, kind: DataPacketKind, rtc_emitter: RtcEmitter) {
    if TAKES_DATA {
        dc.on_message(Some(on_message(rtc_emitter.clone(), kind)));
    }
    dc.on_buffered_amount_change(Some(on_buffered_amount_change(rtc_emitter, kind)));
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use futures_util::StreamExt;
    use libwebrtc::{
        audio_source::native::NativeAudioSource, audio_stream::native::NativeAudioStream,
        peer_connection_factory::native::PeerConnectionFactoryExt, prelude::*,
    };
    use livekit_protocol::{data_packet::Value, DataPacket};
    use prost::Message;

    use super::*;
    use crate::{
        e2ee::{
            key_provider::{KeyProvider, KeyProviderOptions},
            E2eeOptions, EncryptionType,
        },
        rtc_engine::lk_runtime::LkRuntime,
    };

    fn config() -> RtcConfiguration {
        let mut config = RtcConfiguration::default();
        config.continual_gathering_policy = ContinualGatheringPolicy::GatherOnce;
        config
    }

    /// The server offers what it has now, and the client answers.
    async fn negotiate(server: &PeerConnection, client: &PeerConnection) {
        let offer = server.create_offer(OfferOptions::default()).await.unwrap();
        server.set_local_description(offer.clone()).await.unwrap();
        client.set_remote_description(offer).await.unwrap();
        let answer = client.create_answer(AnswerOptions::default()).await.unwrap();
        client.set_local_description(answer).await.unwrap();
        // With the client's addresses in it, the server finds the way.
        while client.ice_gathering_state() != IceGatheringState::Complete {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let answer = client.current_local_description().unwrap();
        server.set_remote_description(answer).await.unwrap();
    }

    /// The loudest sample of a second of a track that is sent plain over a connection that is
    /// up already, taken half a second after it arrived.
    async fn loudest_of_plain_sound(e2ee: E2eeManager) -> u16 {
        const RATE: u32 = 48_000;
        // Outlives all that is made below.
        let runtime = LkRuntime::instance();
        let factory = runtime.pc_factory();
        let server = factory.create_peer_connection(config()).unwrap();
        let client = factory.create_peer_connection(config()).unwrap();
        let mut transport =
            PeerTransport::new(client.clone(), proto::SignalTarget::Subscriber, false);
        let (events_tx, mut events) = mpsc::unbounded_channel();
        forward_pc_events(&mut transport, events_tx, Some(e2ee));
        let _channel = server.create_data_channel(LOSSY_DC_LABEL, DataChannelInit::default());
        negotiate(&server, &client).await;
        while client.connection_state() != PeerConnectionState::Connected {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let source = NativeAudioSource::new(AudioSourceOptions::default(), RATE, 1, 0);
        let track = factory.create_audio_track("tone", source.clone());
        let init = RtpTransceiverInit {
            direction: RtpTransceiverDirection::SendOnly,
            stream_ids: vec!["PA_1|TR_1".into()],
            send_encodings: Vec::new(),
        };
        server.add_transceiver(track.into(), init).unwrap();
        let tone = tokio::spawn(async move {
            let mut every = tokio::time::interval(Duration::from_millis(10));
            loop {
                every.tick().await;
                let mut frame = AudioFrame::new(RATE, 1, RATE / 100);
                for (n, sample) in frame.data.to_mut().iter_mut().enumerate() {
                    *sample = if n / 48 % 2 == 0 { 12_000 } else { -12_000 };
                }
                source.capture_frame(&frame).await.unwrap();
            }
        });
        negotiate(&server, &client).await;
        let rtc_track = loop {
            if let Some(RtcEvent::Track { track, .. }) = events.recv().await {
                break track;
            }
        };
        tokio::time::sleep(Duration::from_millis(500)).await;

        let MediaStreamTrack::Audio(rtc_track) = rtc_track else { panic!("no sound") };
        let mut sound = NativeAudioStream::new(rtc_track, RATE as i32, 1);
        let mut loudest = 0;
        let _ = tokio::time::timeout(Duration::from_secs(1), async {
            while let Some(frame) = sound.next().await {
                let peak = frame.data.iter().map(|s| s.unsigned_abs()).max();
                loudest = loudest.max(peak.unwrap_or(0));
            }
        })
        .await;
        tone.abort();
        server.close();
        client.close();
        loudest
    }

    /// A track is closed from its first packet, however late the room sees it.
    #[tokio::test(flavor = "multi_thread")]
    async fn no_plain_sound_is_heard_with_e2ee_options() {
        let key_provider = KeyProvider::with_shared_key(KeyProviderOptions::default(), vec![1; 32]);
        let options = E2eeOptions { encryption_type: EncryptionType::Gcm, key_provider };
        let without = loudest_of_plain_sound(E2eeManager::new(None, false)).await;
        assert!(without > 5_000, "the tone does not come through: {without}");
        for _ in 0..3 {
            let with = loudest_of_plain_sound(E2eeManager::new(Some(options.clone()), false)).await;
            println!("loudest {with} of {without}");
            assert!(with < 100, "heard {with}");
        }
    }

    /// A server that sends data packets over a real connection is not heard: only the news of
    /// the data channel itself comes out.
    #[tokio::test]
    async fn no_data_packet_is_taken() {
        let factory = PeerConnectionFactory::default();
        let pc = || factory.create_peer_connection(config()).unwrap();
        let (server, client) = (pc(), pc());
        let (events_tx, mut events) = mpsc::unbounded_channel();
        client.on_data_channel(Some(on_data_channel(
            proto::SignalTarget::Subscriber,
            events_tx.clone(),
        )));
        let mut channels = [RELIABLE_DC_LABEL, LOSSY_DC_LABEL]
            .map(|label| server.create_data_channel(label, DataChannelInit::default()).unwrap());
        let (open_tx, mut open) = mpsc::unbounded_channel();
        for dc in &mut channels {
            let open_tx = open_tx.clone();
            dc.on_state_change(Some(Box::new(move |state| {
                let _ = open_tx.send(state);
            })));
        }

        negotiate(&server, &client).await;

        let wait = Duration::from_secs(10);
        let mut received = Vec::new();
        for _ in &channels {
            while tokio::time::timeout(wait, open.recv()).await.unwrap()
                != Some(DataChannelState::Open)
            {}
            let event = tokio::time::timeout(wait, events.recv()).await.unwrap();
            let Some(RtcEvent::DataChannel { mut data_channel, .. }) = event else {
                panic!("{event:?}");
            };
            // The client's own channels carry packets too, with one connection for all.
            forward_dc_events(&mut data_channel, DataPacketKind::Lossy, events_tx.clone());
            received.push(data_channel);
        }
        let header = Value::StreamHeader(proto::data_stream::Header::default());
        let packet = DataPacket { value: Some(header), ..Default::default() }.encode_to_vec();
        for dc in &channels {
            dc.send(&packet, true).unwrap();
        }
        let heard = tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                if let Some(RtcEvent::Data { .. }) = events.recv().await {
                    break;
                }
            }
        });
        assert!(heard.await.is_err(), "a data packet was taken");
    }
}
