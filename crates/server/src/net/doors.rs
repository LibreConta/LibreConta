//! The doors of the program: every place where it is heard, and one line of people behind
//! them. They can be opened and closed while the program works, so a change of the settings
//! needs no new start.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, BodyDataStream, Bytes, HttpBody};
use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use libreconta_core::{Error, Result};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::futures::OwnedNotified;
use tokio::sync::{Mutex as Turn, Notify, mpsc};
use tokio::task::JoinHandle;
use tokio::time::{Instant, Sleep, sleep, timeout};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

use super::{Closed, Door, Network};

/// Who does not finish the greeting of TLS in this time goes away.
const GREETING: Duration = Duration::from_secs(10);
/// Who says nothing for so long at a door of the internet goes away, also in the middle of a
/// file. The time in which the program works on a request does not count.
const SILENCE: Duration = Duration::from_secs(if cfg!(test) { 12 } else { 20 * 60 });
/// The same for a connection by which nobody has signed in yet.
const SILENCE_OF_A_STRANGER: Duration = Duration::from_secs(if cfg!(test) { 5 } else { 60 });
/// The whole head of a request has to come in this time, however the letters are spread.
const HEAD: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 30 });
/// Connections at the doors of the internet, from one address and from all of one [`Kind`]. A
/// browser opens six, and a whole office can be behind one address.
const OF_ONE: usize = 256;
const OF_ALL: usize = 1024;
const OF_A_BROWSER: usize = 6;
/// Strangers get fewer: a program that somebody starts on Linux may often hold 1024 open.
const OF_STRANGERS: usize = 512;

/// From where a request came, and by which door.
#[derive(Clone, Debug)]
pub(crate) struct Peer {
    pub(crate) from: SocketAddr,
    pub(crate) door: Door,
    /// The address of this computer to which the connection stands.
    pub(crate) at: SocketAddr,
    pub(crate) work: Work,
}

/// The requests of one connection, as the program behind the door counts them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Work(Arc<Requests>);

#[derive(Debug, Default)]
struct Requests {
    begun: AtomicUsize,
    ended: AtomicUsize,
    /// The program waits for the rest of a request, so the other side is the silent one.
    asks: AtomicBool,
    /// One of them was of a user who is signed in, or came with a good key.
    known: AtomicBool,
    /// When something last came or went.
    last: Mutex<Option<Instant>>,
}

/// One request that is being worked on, until it is dropped.
pub(crate) struct Working(Work);

impl Work {
    /// The head of a request is whole.
    pub(crate) fn begins(&self) -> Working {
        self.0.begun.fetch_add(1, Ordering::Relaxed);
        Working(self.clone())
    }

    /// The body of a request, watched for who waits for whom.
    pub(crate) fn follows(&self, body: Body) -> Body {
        if body.is_end_stream() {
            return body;
        }
        Body::from_stream(Arriving {
            body: body.into_data_stream(),
            work: self.clone(),
        })
    }

    /// The connection is of somebody who may be here.
    pub(crate) fn is_of_a_user(&self) {
        self.0.known.store(true, Ordering::Relaxed);
    }

    pub(crate) fn known(&self) -> bool {
        self.0.known.load(Ordering::Relaxed)
    }

    fn is_unfinished(&self) -> bool {
        self.0.ended.load(Ordering::Relaxed) < self.0.begun.load(Ordering::Relaxed)
    }

    /// The program itself is what takes long.
    fn is_ours(&self) -> bool {
        self.is_unfinished() && !self.0.asks.load(Ordering::Relaxed)
    }

    fn stirs(&self) {
        *self.0.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    }

    fn last(&self) -> Option<Instant> {
        *self.0.last.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        self.0.0.ended.fetch_add(1, Ordering::Relaxed);
    }
}

struct Arriving {
    body: BodyDataStream,
    work: Work,
}

impl futures_core::Stream for Arriving {
    type Item = std::result::Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let next = Pin::new(&mut self.body).poll_next(cx);
        self.work.0.asks.store(next.is_pending(), Ordering::Relaxed);
        next
    }
}

impl Drop for Arriving {
    fn drop(&mut self) {
        self.work.0.asks.store(false, Ordering::Relaxed);
    }
}

impl Connected<IncomingStream<'_, Doors>> for Peer {
    fn connect_info(stream: IncomingStream<'_, Doors>) -> Self {
        stream.remote_addr().clone()
    }
}

/// Who shares the places with whom: strangers can fill only their own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// It brings everybody from one address, wherever it is.
    Proxy,
    /// This computer.
    Here,
    /// The network of the firm.
    Office,
    Stranger,
}

struct Held {
    kind: Kind,
    /// Of the new addresses of strangers a whole network counts as one.
    from: IpAddr,
    work: Work,
    leave: Arc<Notify>,
}

/// Everybody who is connected at the doors of the internet.
#[derive(Default)]
struct There {
    next: u64,
    held: HashMap<u64, Held>,
}

type Count = Arc<Mutex<There>>;

struct Place {
    number: u64,
    count: Count,
    /// Comes when a new connection has taken this place.
    leave: Pin<Box<OwnedNotified>>,
}

impl Place {
    fn take(count: &Count, from: IpAddr, door: Door, work: &Work) -> Option<Place> {
        let from = from.to_canonical();
        let (kind, from) = match door {
            Door::Proxy => (Kind::Proxy, from),
            _ if from.is_loopback() => (Kind::Here, from),
            _ if super::inside(from) => (Kind::Office, from),
            _ => (Kind::Stranger, super::provider(from)),
        };
        let mut there = count.lock().unwrap_or_else(PoisonError::into_inner);
        let of_kind = |held: &&Held| held.kind == kind;
        let all = there.held.values().filter(of_kind).count();
        let of_one = there.held.values().filter(of_kind);
        let of_one = of_one.filter(|held| held.from == from).count();
        let most = match kind {
            Kind::Proxy | Kind::Here => OF_ALL,
            Kind::Office | Kind::Stranger => OF_ONE,
        };
        if of_one >= most {
            return None;
        }
        let places = match kind {
            Kind::Stranger => OF_STRANGERS,
            _ => OF_ALL,
        };
        if all >= places {
            let leaving = there.silent_stranger().filter(|_| kind == Kind::Stranger)?;
            if let Some(held) = there.held.remove(&leaving) {
                held.leave.notify_one();
            }
        }
        work.stirs();
        let number = there.next;
        there.next += 1;
        let leave = Arc::new(Notify::new());
        let held = Held {
            kind,
            from,
            work: work.clone(),
            leave: leave.clone(),
        };
        there.held.insert(number, held);
        Some(Place {
            number,
            count: count.clone(),
            leave: Box::pin(leave.notified_owned()),
        })
    }
}

impl There {
    /// The one without a session who has been silent the longest, of the address that holds the
    /// most places. Who waits for the program, as in the line for a password, goes only when all
    /// of them do.
    fn silent_stranger(&self) -> Option<u64> {
        let strangers = || {
            let held = self.held.iter();
            held.filter(|(_, h)| h.kind == Kind::Stranger && !h.work.known())
        };
        let mut places: HashMap<IpAddr, usize> = HashMap::new();
        for (_, held) in strangers() {
            *places.entry(held.from).or_default() += 1;
        }
        strangers()
            .min_by_key(|(number, h)| {
                // What one browser opens says nothing.
                let most = Reverse(places.get(&h.from).copied().filter(|n| *n > OF_A_BROWSER));
                (h.work.is_ours(), most, h.work.last(), **number)
            })
            .map(|(number, _)| *number)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut there = self.count.lock().unwrap_or_else(PoisonError::into_inner);
        there.held.remove(&self.number);
    }
}

/// Waits until the place is given to another.
async fn shown_out(place: &mut Option<Place>) {
    match place {
        Some(place) => place.leave.as_mut().await,
        None => std::future::pending().await,
    }
}

enum Way {
    Plain(TcpStream),
    Secure(Box<TlsStream<TcpStream>>),
}

/// One connection, whatever door it came by.
pub(crate) struct Stream {
    way: Way,
    /// At the doors of the internet: until when the next word, or the whole head, must come.
    patience: Option<Pin<Box<Sleep>>>,
    work: Work,
    /// The requests whose head was whole when this one was last looked at.
    begun: usize,
    /// The head of a request is on its way.
    head: bool,
    place: Option<Place>,
}

impl Stream {
    fn wait(&mut self, time: Duration) {
        if let Some(patience) = &mut self.patience {
            patience.as_mut().reset(Instant::now() + time);
        }
    }

    /// How long it may say nothing.
    fn silence(&self) -> Duration {
        if self.work.known() {
            SILENCE
        } else {
            SILENCE_OF_A_STRANGER
        }
    }

    /// Has the head that was on its way become a request since?
    fn look(&mut self) {
        let begun = self.work.0.begun.load(Ordering::Relaxed);
        if begun != self.begun {
            self.begun = begun;
            self.head = false;
            self.wait(self.silence());
        }
    }

    fn heard(&mut self) {
        self.look();
        self.work.stirs();
        if self.work.is_unfinished() {
            self.wait(self.silence());
        } else if !self.head {
            // The first letters of the next request. The others get no more time.
            self.head = true;
            self.wait(HEAD);
        }
    }

    fn said(&mut self) {
        self.look();
        self.work.stirs();
        if !self.head {
            self.wait(self.silence());
        }
    }

    /// Has it been silent for too long, or was its place given to another?
    fn is_over(&mut self, cx: &mut Context<'_>) -> bool {
        self.look();
        let gone = self
            .place
            .as_mut()
            .is_some_and(|place| place.leave.as_mut().poll(cx).is_ready());
        let silent = self
            .patience
            .as_mut()
            .is_some_and(|patience| patience.as_mut().poll(cx).is_ready());
        gone || silent && !self.work.is_ours()
    }
}

impl AsyncRead for Stream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buffer.filled().len();
        let read = match &mut self.way {
            Way::Plain(stream) => Pin::new(stream).poll_read(cx, buffer),
            Way::Secure(stream) => Pin::new(stream).poll_read(cx, buffer),
        };
        if read.is_ready() {
            if buffer.filled().len() > before {
                self.heard();
            }
            return read;
        }
        if self.is_over(cx) {
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        Poll::Pending
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let written = match &mut self.way {
            Way::Plain(stream) => Pin::new(stream).poll_write(cx, bytes),
            Way::Secure(stream) => Pin::new(stream).poll_write(cx, bytes),
        };
        if written.is_ready() {
            self.said();
        }
        written
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut self.way {
            Way::Plain(stream) => Pin::new(stream).poll_flush(cx),
            Way::Secure(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut self.way {
            Way::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
            Way::Secure(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

/// Everybody who came in, by any door, one after the other.
pub(crate) struct Doors {
    line: mpsc::Receiver<(Stream, Peer)>,
}

impl Listener for Doors {
    type Io = Stream;
    type Addr = Peer;

    async fn accept(&mut self) -> (Stream, Peer) {
        match self.line.recv().await {
            Some(next) => next,
            // The opener lives as long as the program.
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<Peer> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Opens and closes the doors.
pub(crate) struct Opener {
    line: mpsc::Sender<(Stream, Peer)>,
    network: std::sync::Weak<super::State>,
    acceptor: TlsAcceptor,
    count: Count,
    open: Turn<HashMap<(SocketAddr, Door), JoinHandle<()>>>,
}

impl Network {
    /// Starts to hear with the main door, which is open already, and opens the others. One that
    /// cannot be opened does not stop the program: the page says it.
    pub(crate) async fn hear(&self, main: TcpListener, door: Door) -> Result<Doors> {
        let (sender, line) = mpsc::channel(64);
        let opener = Opener {
            line: sender,
            network: Arc::downgrade(&self.0),
            acceptor: TlsAcceptor::from(self.certificates.tls()?),
            count: Count::default(),
            open: Turn::default(),
        };
        let mut closed = Vec::new();
        {
            let place = self.main_door().0;
            let mut open = opener.open.lock().await;
            open.insert((place, door), opener.stand(main, door));
            for (place, door) in self.plan(&self.settings()).into_iter().skip(1) {
                match opener.unlock(place, door).await {
                    Ok(stands) => {
                        open.insert((place, door), stands);
                    }
                    Err(error) => closed.push(error),
                }
            }
        }
        self.report(|status| status.closed = closed);
        let _ = self.doors.set(opener);
        Ok(Doors { line })
    }

    /// Is a door open by which other computers come? An Admin opens and closes them while the
    /// program works, so who closes its window asks at that moment.
    pub(crate) fn heard_by_others(&self) -> bool {
        self.doors.get().is_some_and(|opener| {
            // While the doors are being changed, staying cuts nobody off.
            opener
                .open
                .try_lock()
                .ok()
                .is_none_or(|open| open.keys().any(|(_, door)| *door != Door::Own))
        })
    }
}

/// Opens a port. Another program that is just being started holds a copy of every door of this one
/// until it runs, so a port that was closed a moment ago can need a second to be free.
pub(crate) async fn bind(place: SocketAddr) -> io::Result<TcpListener> {
    for _ in 0..20 {
        match TcpListener::bind(place).await {
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                sleep(Duration::from_millis(50)).await;
            }
            opened => return opened,
        }
    }
    TcpListener::bind(place).await
}

fn refused(place: SocketAddr, error: &io::Error) -> Closed {
    let port = place.port();
    let text = match error.kind() {
        io::ErrorKind::AddrInUse => format!(
            "Portul {port} este folosit de alt program al acestui calculator. Opriți acel program sau alegeți alt port"
        ),
        io::ErrorKind::PermissionDenied => format!(
            "Sistemul nu lasă programul să folosească portul {port}. Sub Linux, porturile sub 1024 cer pornirea ca serviciu (vedeți „Pornirea cu calculatorul”); sub Windows, portul poate fi rezervat de alt program"
        ),
        io::ErrorKind::AddrNotAvailable => {
            format!("Adresa {} nu este a acestui calculator", place.ip())
        }
        _ => format!("Portul {port} nu poate fi folosit ({error})"),
    };
    Closed { port, text }
}

/// The same port for the addresses of the new kind, when this computer has any.
fn second(place: SocketAddr) -> Option<TcpListener> {
    if !place.ip().is_unspecified() {
        return None;
    }
    let socket = socket2::Socket::new(socket2::Domain::IPV6, socket2::Type::STREAM, None).ok()?;
    socket.set_only_v6(true).ok()?;
    #[cfg(unix)]
    socket.set_reuse_address(true).ok()?;
    socket.set_nonblocking(true).ok()?;
    let place = SocketAddr::from((Ipv6Addr::UNSPECIFIED, place.port()));
    socket.bind(&place.into()).ok()?;
    socket.listen(1024).ok()?;
    TcpListener::from_std(socket.into()).ok()
}

impl Opener {
    async fn unlock(
        &self,
        place: SocketAddr,
        door: Door,
    ) -> std::result::Result<JoinHandle<()>, Closed> {
        let listener = bind(place).await.map_err(|error| refused(place, &error))?;
        Ok(self.stand(listener, door))
    }

    /// Lets people in by an open door until it is closed.
    fn stand(&self, listener: TcpListener, door: Door) -> JoinHandle<()> {
        let open = matches!(door, Door::Secure | Door::Forward);
        let second = listener.local_addr().ok().filter(|_| open).and_then(second);
        let (line, acceptor, count) =
            (self.line.clone(), self.acceptor.clone(), self.count.clone());
        let network = self.network.clone();
        tokio::spawn(async move {
            loop {
                let beside = async {
                    match &second {
                        Some(second) => second.accept().await,
                        None => std::future::pending().await,
                    }
                };
                let next = tokio::select! {
                    next = listener.accept() => next,
                    next = beside => next,
                    // The program has ended: the port is free for the next one.
                    () = line.closed() => return,
                };
                let Ok((stream, from)) = next else {
                    // Too many open files: what is open has to end first.
                    sleep(Duration::from_millis(200)).await;
                    continue;
                };
                let from = SocketAddr::new(from.ip().to_canonical(), from.port());
                if door == Door::Proxy
                    && !network
                        .upgrade()
                        .is_some_and(|n| Network(n).proxies(from.ip()))
                {
                    continue;
                }
                let guarded = matches!(door, Door::Secure | Door::Forward | Door::Proxy);
                let work = Work::default();
                let mut place = if guarded {
                    let Some(place) = Place::take(&count, from.ip(), door, &work) else {
                        continue;
                    };
                    Some(place)
                } else {
                    None
                };
                let _ = stream.set_nodelay(true);
                let Ok(at) = stream.local_addr() else {
                    continue;
                };
                let peer = Peer {
                    from,
                    door,
                    at,
                    work: work.clone(),
                };
                let patience = guarded.then(|| Box::pin(sleep(HEAD)));
                let (line, acceptor) = (line.clone(), acceptor.clone());
                // Who greets slowly does not hold the door for the others.
                tokio::spawn(async move {
                    let way = if door == Door::Secure {
                        let greeted = tokio::select! {
                            greeted = timeout(GREETING, acceptor.accept(stream)) => greeted,
                            () = shown_out(&mut place) => return,
                        };
                        match greeted {
                            // Let's Encrypt has seen its answer in the greeting itself.
                            Ok(Ok(stream))
                                if stream.get_ref().1.alpn_protocol()
                                    != Some(super::certificate::ACME_TLS) =>
                            {
                                Way::Secure(Box::new(stream))
                            }
                            _ => return,
                        }
                    } else {
                        Way::Plain(stream)
                    };
                    let stream = Stream {
                        way,
                        patience,
                        work,
                        begun: 0,
                        head: true,
                        place,
                    };
                    let _ = line.send((stream, peer)).await;
                });
            }
        })
    }

    /// Closes the doors that are not in the plan and opens the new ones. A connection that came
    /// by a closed one is refused with its next request (`Network::door_at`).
    /// When one cannot be opened, all of them are again as they were. Only the one that sends on
    /// to the secure door may stay closed: the answer says so.
    pub(crate) async fn change(&self, plan: Vec<(SocketAddr, Door)>) -> Result<Vec<Closed>> {
        let mut open = self.open.lock().await;
        let leaving: Vec<_> = open.keys().filter(|d| !plan.contains(d)).copied().collect();
        for door in &leaving {
            self.shut(&mut open, *door).await;
        }
        let (mut fresh, mut closed) = (Vec::new(), Vec::new());
        for (place, door) in plan {
            if open.contains_key(&(place, door)) {
                continue;
            }
            match self.unlock(place, door).await {
                Ok(stands) => {
                    open.insert((place, door), stands);
                    fresh.push((place, door));
                }
                Err(why) if door == Door::Forward => closed.push(why),
                Err(why) => {
                    for door in fresh {
                        self.shut(&mut open, door).await;
                    }
                    for (place, door) in leaving {
                        if let Ok(stands) = self.unlock(place, door).await {
                            open.insert((place, door), stands);
                        }
                    }
                    return Err(Error::Invalid(why.text));
                }
            }
        }
        Ok(closed)
    }

    async fn shut(
        &self,
        open: &mut HashMap<(SocketAddr, Door), JoinHandle<()>>,
        door: (SocketAddr, Door),
    ) {
        if let Some(stands) = open.remove(&door) {
            stands.abort();
            // The port is free only after the task has let it go.
            let _ = stands.await;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn take(count: &Count, from: &str, door: Door) -> Option<Place> {
        Place::take(count, from.parse().unwrap(), door, &Work::default())
    }

    fn there(count: &Count) -> usize {
        count.lock().unwrap().held.len()
    }

    /// How many of 1100 connections are in at the end, each from the next address.
    fn let_in(door: Door, from: impl Fn(u16) -> String) -> usize {
        let count = Count::default();
        let all = (1..=1100).map(|n| take(&count, &from(n), door));
        let held: Vec<Place> = all.flatten().collect();
        let most = there(&count);
        drop(held);
        assert_eq!(there(&count), 0, "each gives its place back");
        most
    }

    fn stranger(n: u16) -> String {
        format!("198.51.{}.{}", n >> 8, n & 255)
    }

    #[test]
    fn a_subscriber_has_so_many_places_and_the_proxy_all_of_them() {
        for door in [Door::Secure, Door::Forward] {
            assert_eq!(let_in(door, |_| "198.51.100.7".to_owned()), 256);
            assert_eq!(let_in(door, |n| format!("2001:db8:1:1::{n:x}")), 256);
            assert_eq!(let_in(door, |n| format!("2001:db8:1:{n:x}::1")), 256);
            assert_eq!(let_in(door, |n| format!("2001:db8:{n:x}::1")), 512);
            assert_eq!(let_in(door, stranger), 512);
            // A whole office can have its addresses from one network.
            assert_eq!(let_in(door, |n| format!("fd00:1:2:3::{n:x}")), 1024);
        }
        assert_eq!(let_in(Door::Proxy, |_| "10.0.0.7".to_owned()), 1024);
    }

    #[test]
    fn strangers_take_no_place_of_the_office_the_proxy_or_this_computer() {
        let count = Count::default();
        let strangers: Vec<_> = (1..=1024)
            .map(|n| take(&count, &stranger(n), Door::Secure))
            .collect();
        assert!(strangers.iter().all(Option::is_some));
        let near: Vec<_> = [
            ("192.168.1.20", Door::Secure),
            ("fd00::20", Door::Secure),
            ("127.0.0.1", Door::Secure),
            ("127.0.0.1", Door::Proxy),
            ("93.184.216.7", Door::Proxy),
        ]
        .into_iter()
        .map(|(from, door)| (from, take(&count, from, door)))
        .collect();
        for (from, place) in &near {
            assert!(place.is_some(), "{from}");
        }
        assert_eq!(there(&count), OF_STRANGERS + near.len(), "nobody had to go");
    }

    /// One end of a real connection that has a place, and the other end.
    async fn connected(place: Place, work: Work) -> (Stream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let other = TcpStream::connect(listener.local_addr().unwrap());
        let (other, next) = tokio::join!(other, listener.accept());
        let stream = Stream {
            way: Way::Plain(next.unwrap().0),
            patience: Some(Box::pin(sleep(Duration::from_secs(600)))),
            work,
            begun: 0,
            head: true,
            place: Some(place),
        };
        (stream, other.unwrap())
    }

    #[tokio::test]
    async fn at_a_full_door_the_silent_one_without_a_session_makes_room() {
        use tokio::io::AsyncReadExt;
        let count = Count::default();
        let mut inside: Vec<(Place, Work)> = (1..=512)
            .map(|n| {
                let work = Work::default();
                let from = stranger(n).parse().unwrap();
                (
                    Place::take(&count, from, Door::Secure, &work).unwrap(),
                    work,
                )
            })
            .collect();
        // A user, one for whom the program works, and one who has just said something.
        inside[0].1.is_of_a_user();
        let _working = inside[1].1.begins();
        inside[2].1.stirs();
        // One of whose file nothing more comes is silent, although his request has begun.
        let _begun = inside[3].1.begins();
        inside[3].1.0.asks.store(true, Ordering::Relaxed);
        let (place, work) = inside.remove(3);
        let number = place.number;
        let (mut stream, _other) = connected(place, work).await;

        let new = take(&count, "203.0.113.9", Door::Secure).expect("a place for the new one");
        assert!(!count.lock().unwrap().held.contains_key(&number));
        let read = timeout(Duration::from_secs(20), stream.read_u8()).await;
        assert!(read.expect("it is closed").is_err());
        drop(stream);
        assert_eq!(
            there(&count),
            OF_STRANGERS,
            "its place is not given back twice"
        );
        for (place, _) in &inside {
            assert!(count.lock().unwrap().held.contains_key(&place.number));
        }

        // The next one goes in the same way, also before its connection is whole.
        let (next, _) = inside.remove(3);
        let mut next = Some(next);
        let second = take(&count, "203.0.113.11", Door::Secure);
        let out = timeout(Duration::from_secs(20), shown_out(&mut next)).await;
        assert!(second.is_some() && out.is_ok());

        // Strangers who all let the program work do not close the door either.
        let _works: Vec<Working> = inside.iter().map(|(_, work)| work.begins()).collect();
        drop((new, second));
        let late: Vec<_> = (1..=3)
            .map(|n| {
                let work = Work::default();
                let from = format!("203.0.114.{n}").parse().unwrap();
                let place = Place::take(&count, from, Door::Secure, &work);
                (place, work.begins(), work)
            })
            .collect();
        assert!(late.iter().all(|(place, ..)| place.is_some()));
        assert_eq!(there(&count), OF_STRANGERS);

        // Users do not make room for each other.
        inside.iter().for_each(|(_, work)| work.is_of_a_user());
        late.iter().for_each(|(.., work)| work.is_of_a_user());
        assert!(take(&count, "203.0.113.10", Door::Secure).is_none());
        assert!(take(&count, "192.168.1.20", Door::Secure).is_some());
    }
}
