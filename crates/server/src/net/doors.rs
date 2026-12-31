//! The doors of the program: every place where it is heard, and one line of people behind
//! them. They can be opened and closed while the program works, so a change of the settings
//! needs no new start.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use libreconta_core::{Error, Result};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as Turn, mpsc};
use tokio::task::JoinHandle;
use tokio::time::{Instant, Sleep, sleep, timeout};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

use super::{Closed, Door, Network};

/// Who does not finish the greeting of TLS in this time goes away.
const GREETING: Duration = Duration::from_secs(10);
/// Who says nothing for so long at a door of the internet goes away. A long takeover of data
/// has to fit in it.
const SILENCE: Duration = Duration::from_secs(20 * 60);
/// Before the first word it is much shorter.
const FIRST_WORD: Duration = Duration::from_secs(30);
/// Connections at the doors of the internet, from one address and from all of them.
const OF_ONE: usize = 64;
const OF_ALL: usize = 1024;

/// From where a request came, and by which door.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Peer {
    pub(crate) from: SocketAddr,
    pub(crate) door: Door,
}

impl Connected<IncomingStream<'_, Doors>> for Peer {
    fn connect_info(stream: IncomingStream<'_, Doors>) -> Self {
        *stream.remote_addr()
    }
}

/// How many are connected from each address, at the doors of the internet.
type Count = Arc<Mutex<HashMap<IpAddr, usize>>>;

struct Place {
    from: IpAddr,
    count: Count,
}

impl Place {
    fn take(count: &Count, from: IpAddr) -> Option<Place> {
        let mut there = count.lock().unwrap_or_else(PoisonError::into_inner);
        let all: usize = there.values().sum();
        let of_one = there.entry(from).or_default();
        // The proxy brings everybody from one address.
        let most = if from.is_loopback() { OF_ALL } else { OF_ONE };
        if *of_one >= most || all >= OF_ALL {
            return None;
        }
        *of_one += 1;
        Some(Place {
            from,
            count: count.clone(),
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut there = self.count.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(left) = there.get_mut(&self.from) {
            *left -= 1;
            if *left == 0 {
                there.remove(&self.from);
            }
        }
    }
}

enum Way {
    Plain(TcpStream),
    Secure(Box<TlsStream<TcpStream>>),
}

/// One connection, whatever door it came by.
pub(crate) struct Stream {
    way: Way,
    /// At the doors of the internet: until when the next word must come.
    patience: Option<Pin<Box<Sleep>>>,
    _place: Option<Place>,
}

impl Stream {
    fn heard(&mut self) {
        if let Some(patience) = &mut self.patience {
            patience.as_mut().reset(Instant::now() + SILENCE);
        }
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
        if let Some(patience) = &mut self.patience
            && patience.as_mut().poll(cx).is_ready()
        {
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
            self.heard();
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
        let listener = TcpListener::bind(place)
            .await
            .map_err(|error| refused(place, &error))?;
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
                let place = if guarded {
                    let Some(place) = Place::take(&count, from.ip()) else {
                        continue;
                    };
                    Some(place)
                } else {
                    None
                };
                let _ = stream.set_nodelay(true);
                let peer = Peer { from, door };
                let patience = guarded.then(|| Box::pin(sleep(FIRST_WORD)));
                let (line, acceptor) = (line.clone(), acceptor.clone());
                // Who greets slowly does not hold the door for the others.
                tokio::spawn(async move {
                    let way = if door == Door::Secure {
                        match timeout(GREETING, acceptor.accept(stream)).await {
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
                        _place: place,
                    };
                    let _ = line.send((stream, peer)).await;
                });
            }
        })
    }

    /// Closes the doors that are not in the plan and opens the new ones. Who is inside stays.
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
