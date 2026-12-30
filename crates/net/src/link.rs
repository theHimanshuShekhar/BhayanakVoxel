//! The in-memory loopback: a connected pair of endpoints in one process. Messages cross it as the
//! bytes of the wire format ([`crate::codec`]), each end's hello first, as they will cross a
//! transport.
//!
//! [`faulty_loopback`] makes one that delays, loses and reorders messages, from a seed and on a
//! clock that the test steps, never the wall clock: the same run every time. Nothing resends, so
//! it shows what the protocol does not survive (the transport of M2 has to give it that).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::codec::{DecodeError, Encoded, Wire, decode_hello, encode_hello};
use crate::{ClientMessage, ServerMessage};

/// The other end is gone, or this end has refused it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Disconnected;

/// Why there is no message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TryRecvError {
    /// None has arrived.
    Empty,
    /// The other end is gone, or this end has refused it.
    Disconnected,
    /// The other end sent bytes that cannot be read, such as a hello of another protocol
    /// version. It is said once: the connection is closed from then on.
    Refused(DecodeError),
}

/// What travels down a channel: a message's bytes, with when they arrive on a faulty link.
struct Packet {
    /// The step of the link's clock from which the receiver sees it, and its place among the
    /// packets of its direction (the hello is 0); both 0 on a link without faults.
    due: (u64, u64),
    bytes: Encoded,
}

/// What one end of a faulty link keeps.
struct Faulty {
    clock: Arc<AtomicU64>,
    /// What happens to what this end sends.
    out: Arc<Mutex<Way>>,
    /// What has been sent to this end and is not due yet, by when it is.
    held: RefCell<BTreeMap<(u64, u64), Encoded>>,
}

#[derive(Clone, Copy)]
enum State {
    AwaitingHello,
    Open,
    Refused,
}

/// One end of a connection: sends `S` and receives `R`, in the order it was sent unless the
/// link is a faulty one.
pub struct Endpoint<S, R> {
    sender: Sender<Packet>,
    receiver: Receiver<Packet>,
    state: Cell<State>,
    faults: Option<Faulty>,
    messages: PhantomData<fn(S) -> R>,
}

/// The client's end of a [`loopback`].
pub type ClientEnd = Endpoint<ClientMessage, ServerMessage>;
/// The server's end of a [`loopback`].
pub type ServerEnd = Endpoint<ServerMessage, ClientMessage>;

impl<S, R> std::fmt::Debug for Endpoint<S, R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Endpoint")
            .field("faulty", &self.faults.is_some())
            .finish_non_exhaustive()
    }
}

impl<S: Wire, R: Wire> Endpoint<S, R> {
    fn new(sender: Sender<Packet>, receiver: Receiver<Packet>, faults: Option<Faulty>) -> Self {
        Self {
            sender,
            receiver,
            state: Cell::new(State::AwaitingHello),
            faults,
            messages: PhantomData,
        }
    }

    pub fn send(&self, message: S) -> Result<(), Disconnected> {
        if matches!(self.state.get(), State::Refused) {
            return Err(Disconnected);
        }
        let bytes = message.encode();
        let due = match &self.faults {
            None => (0, 0),
            Some(faults) => {
                let now = faults.clock.load(Ordering::SeqCst);
                match lock(&faults.out).due(now) {
                    Some(due) => due,
                    // Lost on the way, which the sender does not see.
                    None => return Ok(()),
                }
            }
        };
        self.sender
            .send(Packet { due, bytes })
            .map_err(|_| Disconnected)
    }

    /// The next message, if one has arrived.
    pub fn try_recv(&self) -> Result<R, TryRecvError> {
        loop {
            if matches!(self.state.get(), State::Refused) {
                return Err(TryRecvError::Disconnected);
            }
            let bytes = self.next_bytes()?;
            let read = match self.state.get() {
                State::AwaitingHello => decode_hello(&bytes).map(|()| None),
                _ => R::decode(&bytes).map(Some),
            };
            match read {
                Ok(Some(message)) => return Ok(message),
                Ok(None) => self.state.set(State::Open),
                Err(why) => {
                    self.state.set(State::Refused);
                    return Err(TryRecvError::Refused(why));
                }
            }
        }
    }

    /// The bytes of the next message that is due.
    fn next_bytes(&self) -> Result<Encoded, TryRecvError> {
        let Some(faults) = &self.faults else {
            return match self.receiver.try_recv() {
                Ok(packet) => Ok(packet.bytes),
                Err(mpsc::TryRecvError::Empty) => Err(TryRecvError::Empty),
                Err(mpsc::TryRecvError::Disconnected) => Err(TryRecvError::Disconnected),
            };
        };
        let mut held = faults.held.borrow_mut();
        let gone = loop {
            match self.receiver.try_recv() {
                Ok(packet) => {
                    held.insert(packet.due, packet.bytes);
                }
                Err(mpsc::TryRecvError::Empty) => break false,
                Err(mpsc::TryRecvError::Disconnected) => break true,
            }
        };
        let now = faults.clock.load(Ordering::SeqCst);
        match held.first_entry() {
            Some(entry) if entry.key().0 <= now => Ok(entry.remove()),
            // What is still on its way arrives even from an end that has gone.
            None if gone => Err(TryRecvError::Disconnected),
            _ => Err(TryRecvError::Empty),
        }
    }
}

/// A connected pair of endpoints in one process, over channels. Each end's hello is the first
/// thing that the other receives.
pub fn loopback() -> (ClientEnd, ServerEnd) {
    connect(None, None, &encode_hello())
}

/// [`loopback`] with the faults of each end, and with `hello` as what each end says first (the
/// tests say another).
fn connect(
    client: Option<Faulty>,
    server: Option<Faulty>,
    hello: &Encoded,
) -> (ClientEnd, ServerEnd) {
    let (to_server, from_client) = mpsc::channel();
    let (to_client, from_server) = mpsc::channel();
    // The hello does not go through the faults: setting up a connection is the transport's, and
    // it resends its own.
    for sender in [&to_server, &to_client] {
        let packet = Packet {
            due: (0, 0),
            bytes: *hello,
        };
        // The receiver is held just above, so this cannot fail.
        let _ = sender.send(packet);
    }
    (
        Endpoint::new(to_server, from_server, client),
        Endpoint::new(to_client, from_client, server),
    )
}

/// What a faulty link does to the messages that go one way. Times are in steps of the link's
/// clock ([`Link::step`]): a test makes a step a tick. The default does nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Faults {
    /// How long every message takes to arrive.
    pub latency: u32,
    /// Extra time, drawn for each message from 0 to this. It does not reorder: a message that is
    /// held up holds up those sent after it, as on an ordered stream.
    pub jitter: u32,
    /// How many messages in a thousand never arrive.
    pub loss_per_mille: u16,
    /// How many messages in a thousand are held back by 1 to `reorder_delay` steps more, and
    /// do not hold up those sent after them, which may so overtake them.
    pub reorder_per_mille: u16,
    pub reorder_delay: u32,
}

/// One direction of a faulty link.
struct Way {
    faults: Faults,
    dice: Dice,
    /// The latest step at which a message that keeps the order is due.
    last_due: u64,
    /// Messages sent, lost ones included.
    sent: u64,
    lost: u64,
    reordered: u64,
}

impl Way {
    fn new(faults: Faults, seed: u64) -> Self {
        Self {
            faults,
            dice: Dice(seed),
            last_due: 0,
            sent: 0,
            lost: 0,
            reordered: 0,
        }
    }

    /// When a message sent at `now` arrives, or `None` if it is lost.
    fn due(&mut self, now: u64) -> Option<(u64, u64)> {
        let faults = self.faults;
        // From 1: the hello is packet 0 of its direction.
        self.sent += 1;
        let nth = self.sent;
        if self.dice.below(1000) < u64::from(faults.loss_per_mille) {
            self.lost += 1;
            return None;
        }
        let mut due =
            now + u64::from(faults.latency) + self.dice.below(u64::from(faults.jitter) + 1);
        if faults.reorder_delay > 0 && self.dice.below(1000) < u64::from(faults.reorder_per_mille) {
            self.reordered += 1;
            due += 1 + self.dice.below(u64::from(faults.reorder_delay));
        } else {
            due = due.max(self.last_due);
            self.last_due = due;
        }
        Some((due, nth))
    }
}

/// SplitMix64: the same numbers from a seed on every platform.
pub(crate) struct Dice(pub(crate) u64);

impl Dice {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    /// A number from 0 to `bound - 1`; `bound` is above 0 and small beside `u64::MAX`, so the
    /// bias of the remainder does not matter.
    pub(crate) fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

fn lock(way: &Mutex<Way>) -> MutexGuard<'_, Way> {
    way.lock().expect("a link's lock is not poisoned")
}

/// The test's hand on a [`faulty_loopback`]: its clock and its faults.
pub struct Link {
    clock: Arc<AtomicU64>,
    to_server: Arc<Mutex<Way>>,
    to_client: Arc<Mutex<Way>>,
}

impl Link {
    /// Moves the clock on by one step.
    pub fn step(&self) {
        self.clock.fetch_add(1, Ordering::SeqCst);
    }

    /// Changes what happens to the messages that the client sends from now on.
    pub fn set_to_server(&self, faults: Faults) {
        lock(&self.to_server).faults = faults;
    }

    /// Changes what happens to the messages that the server sends from now on.
    pub fn set_to_client(&self, faults: Faults) {
        lock(&self.to_client).faults = faults;
    }

    /// Messages lost so far, both ways together.
    pub fn lost(&self) -> u64 {
        lock(&self.to_server).lost + lock(&self.to_client).lost
    }

    /// Messages held back to be overtaken so far, both ways together.
    pub fn reordered(&self) -> u64 {
        lock(&self.to_server).reordered + lock(&self.to_client).reordered
    }
}

/// A [`loopback`] that treats what the client sends as `to_server` says and what the server sends
/// as `to_client` says, the draws made from `seed`.
pub fn faulty_loopback(
    seed: u64,
    to_server: Faults,
    to_client: Faults,
) -> (ClientEnd, ServerEnd, Link) {
    let clock = Arc::new(AtomicU64::new(0));
    let to_server = Arc::new(Mutex::new(Way::new(to_server, seed)));
    // Its own draws, whatever the other way sends.
    let to_client = Arc::new(Mutex::new(Way::new(to_client, Dice(seed).next())));
    let end = |out: &Arc<Mutex<Way>>| {
        Some(Faulty {
            clock: Arc::clone(&clock),
            out: Arc::clone(out),
            held: RefCell::new(BTreeMap::new()),
        })
    };
    let (client, server) = connect(end(&to_server), end(&to_client), &encode_hello());
    let link = Link {
        clock,
        to_server,
        to_client,
    };
    (client, server, link)
}

#[cfg(test)]
mod tests {
    use brick_store::VoxelCoord;

    use super::*;
    use crate::{EditOp, PROTOCOL_VERSION, RejectReason};

    fn edit(client_seq: u64) -> ClientMessage {
        ClientMessage::Edit {
            client_seq,
            op: EditOp::dig_sphere(VoxelCoord([client_seq as i32, -1, 0]), 10),
        }
    }

    #[test]
    fn messages_arrive_in_the_order_they_were_sent_in_each_direction() {
        let (client, server) = loopback();
        for seq in 0..5 {
            client.send(edit(seq)).unwrap();
        }
        for seq in 0..5 {
            assert_eq!(server.try_recv(), Ok(edit(seq)));
        }
        assert_eq!(server.try_recv(), Err(TryRecvError::Empty));

        let rejected = ServerMessage::Rejected {
            client_seq: 3,
            reason: RejectReason::BrushTooLarge,
        };
        server.send(rejected).unwrap();
        assert_eq!(client.try_recv(), Ok(rejected));
        assert_eq!(client.try_recv(), Err(TryRecvError::Empty));
    }

    #[test]
    fn a_dropped_end_is_seen_by_the_other() {
        let (client, server) = loopback();
        drop(server);
        assert_eq!(client.send(edit(0)), Err(Disconnected));
        assert_eq!(client.try_recv(), Err(TryRecvError::Disconnected));
    }

    /// A hello of another version, which is the current one with its version changed, and longer,
    /// as a later version's may be.
    fn hello_of(version: u16) -> Encoded {
        let mut bytes = encode_hello().to_vec();
        bytes[4..6].copy_from_slice(&version.to_le_bytes());
        bytes.extend([9; 3]);
        Encoded::from_slice(&bytes)
    }

    #[test]
    fn a_peer_of_another_version_is_refused_once_and_nothing_it_sends_is_read() {
        let other = PROTOCOL_VERSION + 1;
        let (client, server) = connect(None, None, &hello_of(other));
        client.send(edit(0)).unwrap();
        let why = DecodeError::UnsupportedVersion { got: other };
        assert_eq!(server.try_recv(), Err(TryRecvError::Refused(why)));
        assert_eq!(server.try_recv(), Err(TryRecvError::Disconnected));
        assert_eq!(
            server.send(ServerMessage::Rejected {
                client_seq: 0,
                reason: RejectReason::TooSoon
            }),
            Err(Disconnected)
        );
        assert_eq!(
            why.to_string(),
            format!(
                "protocol version {other} is not supported: this build speaks version \
                 {PROTOCOL_VERSION}"
            )
        );
    }

    #[test]
    fn a_peer_that_does_not_say_hello_is_refused() {
        let (client, server) = connect(None, None, &edit(0).encode());
        assert_eq!(
            client.try_recv(),
            Err(TryRecvError::Refused(DecodeError::NotHello))
        );
        drop(server);
    }

    /// What arrives at each step when 200 messages are sent one a step.
    fn run(seed: u64, faults: Faults) -> (Vec<(u64, u64)>, u64, u64) {
        let (client, server, link) = faulty_loopback(seed, faults, Faults::default());
        let mut arrived = Vec::new();
        for step in 0..260 {
            if step < 200 {
                client.send(edit(step)).unwrap();
            }
            while let Ok(ClientMessage::Edit { client_seq, .. }) = server.try_recv() {
                arrived.push((step, client_seq));
            }
            link.step();
        }
        (arrived, link.lost(), link.reordered())
    }

    #[test]
    fn a_faulty_link_without_faults_delivers_at_once_and_in_order() {
        let (arrived, lost, reordered) = run(1, Faults::default());
        assert_eq!(arrived, (0..200).map(|n| (n, n)).collect::<Vec<_>>());
        assert_eq!((lost, reordered), (0, 0));
    }

    #[test]
    fn latency_and_jitter_delay_without_reordering() {
        let faults = Faults {
            latency: 5,
            jitter: 4,
            ..Faults::default()
        };
        let (arrived, lost, reordered) = run(2, faults);
        assert_eq!((arrived.len(), lost, reordered), (200, 0, 0));
        for (n, &(step, seq)) in arrived.iter().enumerate() {
            assert_eq!(seq, n as u64);
            assert!((5..=9).contains(&(step - seq)), "{seq} took {}", step - seq);
        }
        assert!(arrived.iter().any(|&(step, seq)| step - seq != 5));
    }

    #[test]
    fn loss_and_reordering_are_the_same_for_a_seed_and_differ_between_seeds() {
        let faults = Faults {
            latency: 3,
            jitter: 2,
            loss_per_mille: 100,
            reorder_per_mille: 100,
            reorder_delay: 6,
        };
        let first = run(3, faults);
        assert_eq!(run(3, faults), first);
        assert_ne!(run(4, faults), first);
        let (arrived, lost, reordered) = first;
        assert!(lost > 0 && reordered > 0);
        assert_eq!(arrived.len() as u64 + lost, 200);
        assert!(arrived.windows(2).any(|pair| pair[1].1 < pair[0].1));
    }

    #[test]
    fn what_is_on_its_way_arrives_from_an_end_that_has_gone() {
        let faults = Faults {
            latency: 2,
            ..Faults::default()
        };
        let (client, server, link) = faulty_loopback(5, faults, faults);
        client.send(edit(0)).unwrap();
        drop(client);
        assert_eq!(server.try_recv(), Err(TryRecvError::Empty));
        link.step();
        link.step();
        assert_eq!(server.try_recv(), Ok(edit(0)));
        assert_eq!(server.try_recv(), Err(TryRecvError::Disconnected));
    }
}
