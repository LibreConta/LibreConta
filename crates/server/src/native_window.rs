//! The window of the program on Windows: a frame of our own, with the screens drawn inside by
//! WebView2, the part of Windows made for this. The program works in the same process.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Where the window stood, and in which theme its screens were. Kept beside the books, not in them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Place {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    maximized: bool,
    dark: Option<bool>,
    /// The user has read that the program stays on for the other computers without its window.
    told_stays: bool,
}

impl Default for Place {
    fn default() -> Place {
        Place {
            x: i32::MIN,
            y: i32::MIN,
            width: 1280,
            height: 860,
            maximized: false,
            dark: None,
            told_stays: false,
        }
    }
}

impl Place {
    fn read(file: &Path) -> Place {
        let read = fs::read(file).ok();
        read.and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default()
    }

    fn write(&self, file: &Path) {
        if let Ok(text) = serde_json::to_vec(self) {
            // The next start then opens the window in the middle.
            let _ = fs::write(file, text);
        }
    }

    /// Can its title bar be reached on one of these screens? A screen that is gone would hide it.
    fn seen(&self, screens: &[(i32, i32, u32, u32)]) -> bool {
        let (left, top) = (i64::from(self.x), i64::from(self.y));
        let right = left + i64::from(self.width);
        screens.iter().any(|&(x, y, width, height)| {
            let (x, y) = (i64::from(x), i64::from(y));
            let shown = right.min(x + i64::from(width)) - left.max(x);
            shown >= 120 && top >= y - 8 && top <= y + i64::from(height) - 40
        })
    }
}

/// What the page says to its window.
#[derive(Debug, PartialEq)]
enum Said {
    /// It is drawn: the window can be shown.
    Ready,
    Theme {
        dark: bool,
    },
    /// The user leaves the program.
    Close,
    /// It asks something before it lets the window close.
    Busy,
    /// The page of ANAF, where the user shows the certificate, and the address to which ANAF
    /// sends the user back.
    Anaf {
        page: String,
        back: String,
    },
    /// A saved file, by its number: opened, or shown in its folder.
    Open(usize),
    Folder(usize),
}

fn said(text: &str) -> Option<Said> {
    let number = |name: &str| text.strip_prefix(name)?.parse().ok();
    match text {
        "ready" => Some(Said::Ready),
        "dark" | "light" => Some(Said::Theme {
            dark: text == "dark",
        }),
        "close" => Some(Said::Close),
        "busy" => Some(Said::Busy),
        _ => number("open:")
            .map(Said::Open)
            .or_else(|| number("folder:").map(Said::Folder))
            .or_else(|| anaf(text)),
    }
}

/// Only the authorisation of ANAF opens in a window of the program, no other page.
fn anaf(text: &str) -> Option<Said> {
    let (back, page) = text.strip_prefix("anaf:")?.split_once('|')?;
    let authorisation = format!("{}/authorize?", libreconta_core::spv::OAUTH);
    (page.starts_with(&authorisation) && back.starts_with("https://")).then(|| Said::Anaf {
        page: page.to_owned(),
        back: back.to_owned(),
    })
}

/// Has ANAF sent the user back? The address counts whole, up to what ANAF adds to it.
fn sent_back(back: &str, url: &str) -> bool {
    url.strip_prefix(back)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['?', '#']))
}

/// Is this a page of the program? Everything else belongs in the browser of the user.
fn own_page(address: &str, url: &str) -> bool {
    url == "about:blank"
        || url
            .strip_prefix(address)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '#', '?']))
        || url
            .strip_prefix("blob:")
            .is_some_and(|inner| own_page(address, inner))
}

/// Can this file be opened with one click? Those that the program makes and plain papers can;
/// what else a user attached is only shown in its folder, because it could run.
fn only_a_paper(file: &Path) -> bool {
    const PAPERS: &str = " xml pdf xlsx ods csv txt zip json png jpg jpeg p7s dbf ";
    let end = file.extension().unwrap_or_default().to_string_lossy();
    !end.is_empty() && PAPERS.contains(&format!(" {} ", end.to_ascii_lowercase()))
}

/// The program that waits in the browser window of the time when it was called TheOSAGA kept
/// widths of columns, filters and the size of the letters there. The new window reads the same
/// files, so they come along when it has none.
fn take_old_choices(user: &Path, profile: &Path) {
    let store = |folder: PathBuf| folder.join("Default").join("Local Storage").join("leveldb");
    let (old, new) = (
        store(user.join("TheOSAGA-fereastra")),
        store(profile.join("EBWebView")),
    );
    if new.exists() || !old.is_dir() {
        return;
    }
    let copy = || -> std::io::Result<()> {
        fs::create_dir_all(&new)?;
        for file in fs::read_dir(&old)? {
            let file = file?;
            if file.file_type()?.is_file() && file.file_name() != "LOCK" {
                fs::copy(file.path(), new.join(file.file_name()))?;
            }
        }
        Ok(())
    };
    if copy().is_err() {
        let _ = fs::remove_dir_all(&new);
    }
}

#[cfg(windows)]
pub(crate) use shown::main;

#[cfg(windows)]
mod shown {
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitCode};
    use std::sync::mpsc::{Receiver, channel};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
    use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
    use tao::event::{Event, StartCause, WindowEvent};
    use tao::event_loop::{
        ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget,
    };
    use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows};
    use tao::window::{Icon, Theme, Window, WindowBuilder};
    use tokio::sync::Notify;
    use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows};

    use super::{Place, Said, only_a_paper, own_page, said, take_old_choices};
    use crate::api::Window as Files;
    use crate::net::Network;
    use crate::start::{
        self, Asked, Failed, Start, bring_forward_soon, open_outside, options, own_books,
    };

    const NAME: &str = "LibreConta";
    /// A page that does not answer cannot keep the window open for longer.
    const PATIENCE: Duration = Duration::from_secs(3);
    const RUNTIME: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

    enum Told {
        Front,
        /// The answer of ANAF, caught in its window before it is loaded.
        Anaf(String),
        Page(String),
        Title(String),
        Outside(String),
        /// The program ended by itself: an Admin stopped it, or it failed.
        Ended(Option<String>),
    }

    /// What the window needs to know about the program behind it.
    struct Behind {
        first: String,
        address: String,
        /// Says whether other computers use it too, so it goes on when the window is closed.
        /// Nothing, like `stop`, when this process only shows the books of another one.
        network: Option<Network>,
        /// Nothing when another process has the books and this one only shows them.
        stop: Option<Arc<Notify>>,
    }

    fn tell(text: &str) {
        say(MessageLevel::Error, text);
    }

    fn say(level: MessageLevel, text: &str) {
        MessageDialog::new()
            .set_level(level)
            .set_title(NAME)
            .set_description(text)
            .set_buttons(MessageButtons::Ok)
            .show();
    }

    pub(crate) fn main() -> ExitCode {
        match run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                tell(&format!("LibreConta nu a pornit.\n\n{error}"));
                ExitCode::FAILURE
            }
        }
    }

    /// The program in a browser, as long as its console stays open.
    fn in_the_browser(data: &Path) -> Result<(), Failed> {
        let own = std::env::current_exe()?;
        let program = own.with_file_name("libreconta-server.exe");
        Command::new(program)
            .arg("--open")
            .arg("--data")
            .arg(data)
            .spawn()?;
        Ok(())
    }

    /// Windows 11 has the part that draws the screens; an old Windows 10 can be without it, and
    /// somewhere it can be broken.
    fn without_runtime(data: &Path) -> Result<(), Failed> {
        let (install, browser) = ("Instalez componenta", "Lucrez în browser");
        let answer = MessageDialog::new()
            .set_level(MessageLevel::Warning)
            .set_title(NAME)
            .set_description(
                "Fereastra programului are nevoie de Microsoft Edge WebView2, o componentă gratuită a Windows. Lipsește sau nu funcționează pe acest calculator.\n\n\
                 Instalați-o de la Microsoft, apoi porniți din nou LibreConta. Până atunci puteți lucra în browser, cu aceleași ecrane.",
            )
            .set_buttons(MessageButtons::YesNoCancelCustom(
                install.to_owned(),
                browser.to_owned(),
                "Renunț".to_owned(),
            ))
            .show();
        match answer {
            MessageDialogResult::Custom(chosen) if chosen == install => {
                open_outside(RUNTIME.as_ref());
                Ok(())
            }
            MessageDialogResult::Custom(chosen) if chosen == browser => in_the_browser(data),
            _ => Ok(()),
        }
    }

    /// Starts the program on a thread of its own and says when it answers, then when it ended.
    fn work(
        data: PathBuf,
        port: Option<u16>,
        files: Arc<Files>,
        events: EventLoopProxy<Told>,
    ) -> (Receiver<Result<Option<Behind>, Failed>>, Receiver<()>) {
        let (started, answer) = channel();
        let (over, end) = channel();
        std::thread::spawn(move || {
            let runtime = match tokio::runtime::Runtime::new() {
                Ok(runtime) => runtime,
                Err(error) => {
                    let _ = started.send(Err(error.into()));
                    return;
                }
            };
            let ended = runtime.block_on(async {
                let ready = match start::prepare(&data, port, Some(files)).await {
                    Ok(Start::Ready(ready)) => ready,
                    Ok(Start::Taken(_)) => {
                        let (asked, address) = bring_forward_soon(&data);
                        let _ = started.send(match asked {
                            Asked::Shown => Ok(None),
                            Asked::NoWindow => Ok(Some(Behind {
                                first: address.clone(),
                                address,
                                network: None,
                                stop: None,
                            })),
                            Asked::Silent => {
                                Err(format!("Alt program folosește dosarul {}.", data.display())
                                    .into())
                            }
                        });
                        return None;
                    }
                    Err(error) => {
                        let _ = started.send(Err(error));
                        return None;
                    }
                };
                let stop = ready.stop.clone();
                let behind = Behind {
                    first: ready.first.clone(),
                    address: ready.address.clone(),
                    network: Some(ready.network.clone()),
                    stop: Some(stop.clone()),
                };
                if started.send(Ok(Some(behind))).is_err() {
                    return None;
                }
                let served = ready.serve(async move { stop.notified().await }).await;
                Some(served.err().map(|error| error.to_string()))
            });
            if let Some(error) = ended {
                let _ = events.send_event(Told::Ended(error));
            }
            let _ = over.send(());
        });
        (answer, end)
    }

    fn run() -> Result<(), Failed> {
        let options = options(std::env::args_os().skip(1))?;
        let user =
            start::user_folder().ok_or("Windows nu spune unde este dosarul utilizatorului")?;
        let books = match options.data {
            Some(data) => start::books(data)?,
            None => own_books(&user)?,
        };
        // At every start, for as long as they stand there: they may be the ones that are missed.
        if let Some(note) = books.note() {
            say(MessageLevel::Info, &note);
        }
        let data = books.folder;
        if wry::webview_version().is_err() {
            return without_runtime(&data);
        }
        let events = EventLoopBuilder::<Told>::with_user_event().build();
        let proxy = Mutex::new(events.create_proxy());
        let front = move || {
            if let Ok(proxy) = proxy.lock() {
                let _ = proxy.send_event(Told::Front);
            }
        };
        let downloads = dirs::download_dir().unwrap_or_else(|| user.join("Downloads"));
        let files = Files::new(Box::new(front), downloads);
        let (answer, end) = work(
            data.clone(),
            options.port,
            files.clone(),
            events.create_proxy(),
        );
        // Nothing when the window that was open already came forward.
        let Some(behind) = answer.recv()?? else {
            return Ok(());
        };
        let profile = user.join("LibreConta-fereastra");
        std::fs::create_dir_all(&profile)?;
        take_old_choices(&user, &profile);
        let place = Place::read(&profile.join("fereastra.json"));
        let window = frame(&events, &place)?;
        let mut context = WebContext::new(Some(profile.clone()));
        let made = view(
            &window,
            &mut context,
            &behind,
            &place,
            &events.create_proxy(),
        );
        let Ok(view) = made else {
            if let Some(stop) = &behind.stop {
                stop.notify_one();
                let _ = end.recv_timeout(Duration::from_secs(10));
            }
            return without_runtime(&data);
        };
        let told = events.create_proxy();
        show(
            events,
            Shown {
                window,
                view,
                context,
                told,
                anaf: None,
                behind,
                place,
                file: profile.join("fereastra.json"),
                end,
                files,
                asked: None,
                drawn: false,
                ready: false,
                waited: Instant::now() + PATIENCE,
            },
        )
    }

    fn theme(dark: bool) -> Theme {
        if dark { Theme::Dark } else { Theme::Light }
    }

    /// The ground of the screens, so that the first moment has their colour.
    fn ground(dark: bool) -> (u8, u8, u8, u8) {
        if dark {
            (10, 31, 38, 255)
        } else {
            (227, 236, 236, 255)
        }
    }

    /// The frame, hidden until the page is drawn.
    fn frame(events: &EventLoop<Told>, place: &Place) -> Result<Window, Failed> {
        let icon = |size| Icon::from_resource(1, Some(PhysicalSize::new(size, size))).ok();
        let dark = place.dark.unwrap_or(false);
        let mut builder = WindowBuilder::new()
            .with_title(NAME)
            .with_visible(false)
            .with_window_icon(icon(32))
            .with_taskbar_icon(icon(64))
            .with_theme(place.dark.map(theme))
            .with_background_color(ground(dark))
            .with_min_inner_size(LogicalSize::new(800.0, 560.0))
            .with_maximized(place.maximized);
        let screens: Vec<_> = events
            .available_monitors()
            .map(|m| {
                (
                    m.position().x,
                    m.position().y,
                    m.size().width,
                    m.size().height,
                )
            })
            .collect();
        builder = if place.seen(&screens) {
            builder
                .with_position(PhysicalPosition::new(place.x, place.y))
                .with_inner_size(PhysicalSize::new(place.width, place.height))
        } else {
            middle(events, builder)
        };
        Ok(builder.build(events)?)
    }

    /// In the middle of the first screen, and never larger than it.
    fn middle(events: &EventLoop<Told>, builder: WindowBuilder) -> WindowBuilder {
        let Some(screen) = events.primary_monitor() else {
            return builder;
        };
        let (scale, full) = (screen.scale_factor(), screen.size());
        let usual = Place::default();
        let fit = |wanted: u32, room: u32| {
            let wanted = f64::from(wanted) * scale;
            wanted.min(f64::from(room) * 0.92).round()
        };
        let (width, height) = (fit(usual.width, full.width), fit(usual.height, full.height));
        let at =
            |start: i32, room: u32, size: f64| f64::from(start) + (f64::from(room) - size) / 2.0;
        builder
            .with_inner_size(PhysicalSize::new(width, height))
            .with_position(PhysicalPosition::new(
                at(screen.position().x, full.width, width),
                at(screen.position().y, full.height, height) * 0.8,
            ))
    }

    fn view(
        window: &Window,
        context: &mut WebContext,
        behind: &Behind,
        place: &Place,
        events: &EventLoopProxy<Told>,
    ) -> Result<WebView, Failed> {
        let send = |make: fn(String) -> Told| {
            let events = events.clone();
            move |text: String| {
                let _ = events.send_event(make(text));
            }
        };
        let (page, title) = (send(Told::Page), send(Told::Title));
        let (outside, elsewhere) = (send(Told::Outside), send(Told::Outside));
        let address = behind.address.clone();
        let view = WebViewBuilder::new_with_web_context(context)
            .with_url(&behind.first)
            // The page keeps its theme by address, and the address can change.
            .with_initialization_script(match place.dark {
                Some(true) => "window.keptTheme = 'dark';",
                Some(false) => "window.keptTheme = 'light';",
                None => "",
            })
            .with_background_color(ground(place.dark.unwrap_or(false)))
            .with_ipc_handler(move |request| page(request.body().clone()))
            .with_document_title_changed_handler(title)
            .with_navigation_handler(move |url| {
                let own = own_page(&address, &url);
                if !own {
                    outside(url);
                }
                own
            })
            .with_new_window_req_handler(move |url, _| {
                elsewhere(url);
                NewWindowResponse::Deny
            })
            .with_clipboard(true)
            .with_devtools(false)
            // The function keys, Ctrl+F and the zoom belong to the screens, as in any program.
            .with_browser_accelerator_keys(false)
            .with_hotkeys_zoom(false)
            .with_general_autofill_enabled(false)
            .with_additional_browser_args(arguments())
            .with_focused(true)
            .build(window)?;
        Ok(view)
    }

    /// The page of ANAF in a window of its own. The certificates are those of Windows, as in Edge.
    /// Nothing of an earlier try is left in it: else ANAF goes on with the certificate of that one.
    fn anaf_window(
        events: &EventLoopWindowTarget<Told>,
        told: &EventLoopProxy<Told>,
        context: &mut WebContext,
        page: &str,
        back: String,
    ) -> Option<(Window, WebView)> {
        let window = WindowBuilder::new()
            .with_title("LibreConta: autorizarea la ANAF")
            .with_inner_size(LogicalSize::new(980.0, 760.0))
            .build(events)
            .ok()?;
        let told = told.clone();
        let view = WebViewBuilder::new_with_web_context(context)
            .with_url(page)
            .with_incognito(true)
            .with_navigation_handler(move |url| {
                if super::sent_back(&back, &url) {
                    let _ = told.send_event(Told::Anaf(url));
                    return false;
                }
                url.starts_with("https://") || url == "about:blank"
            })
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_devtools(false)
            .with_additional_browser_args(arguments())
            .with_focused(true)
            .build(&window)
            .ok()?;
        window.set_focus();
        Some((window, view))
    }

    /// No bars of the browser over a selected text, and no question to Microsoft about each file
    /// that the program saves.
    fn arguments() -> String {
        let usual = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";
        // For the tests of the window, never in the program that is given out.
        let more = std::env::var("LIBRECONTA_WEBVIEW").ok();
        match more.filter(|_| cfg!(debug_assertions)) {
            Some(more) => format!("{usual} {more}"),
            None => usual.to_owned(),
        }
    }

    struct Shown {
        window: Window,
        view: WebView,
        context: WebContext,
        told: EventLoopProxy<Told>,
        /// The window of ANAF, while the user shows the certificate.
        anaf: Option<(Window, WebView)>,
        behind: Behind,
        place: Place,
        file: PathBuf,
        end: Receiver<()>,
        files: Arc<Files>,
        /// The page was asked whether the window can close.
        asked: Option<Instant>,
        drawn: bool,
        /// The page itself has said so: from then on it can hold something typed.
        ready: bool,
        waited: Instant,
    }

    impl Shown {
        fn front(&self) {
            self.window.set_visible(true);
            self.window.set_minimized(false);
            self.window.set_focus();
            let _ = self.view.focus();
        }

        fn draw(&mut self) {
            if !self.drawn {
                self.drawn = true;
                self.front();
            }
        }

        /// Only the size of the free window is kept: the one behind a maximized window too.
        fn moved(&mut self) {
            self.place.maximized = self.window.is_maximized();
            if self.place.maximized || self.window.is_minimized() || !self.window.is_visible() {
                return;
            }
            if let Ok(at) = self.window.outer_position() {
                (self.place.x, self.place.y) = (at.x, at.y);
            }
            let size = self.window.inner_size();
            (self.place.width, self.place.height) = (size.width, size.height);
        }

        /// The user closes the window. The page asks about what was typed and not saved; when it
        /// does not answer, the second try closes it. A page that is not loaded cannot hear it.
        fn closing(&mut self) -> bool {
            if self.asked.is_some_and(|at| at.elapsed() > PATIENCE) || !self.ready {
                return true;
            }
            self.asked.get_or_insert_with(Instant::now);
            self.view
                .evaluate_script("dispatchEvent(new Event('leaving'))")
                .is_err()
        }

        /// True when the program ends with its window.
        fn close(&mut self) -> bool {
            self.place.write(&self.file);
            self.asked = None;
            let others = self.behind.network.as_ref();
            if others.is_some_and(Network::heard_by_others) {
                // It goes on for the other computers. A new start brings the window back.
                self.window.set_visible(false);
                if !self.place.told_stays {
                    self.place.told_stays = true;
                    self.place.write(&self.file);
                    say(
                        MessageLevel::Info,
                        "LibreConta rămâne pornit, pentru că se folosește și de pe alte calculatoare. Pictograma lui deschide din nou fereastra.\n\nCa să îl opriți de tot: Administrare, Întreținere BD, Client-Server, „Opresc programul”.",
                    );
                }
                return false;
            }
            true
        }

        /// Ends the program, whatever its browser part does: a call to the window can wait for
        /// it, so the books are closed first and on another thread.
        fn finish(&mut self) {
            let (over, done) = channel();
            let end = std::mem::replace(&mut self.end, channel().1);
            let stop = self.behind.stop.take();
            if let Some(stop) = &stop {
                stop.notify_one();
            }
            std::thread::spawn(move || {
                if stop.is_some() {
                    // What was asked before is finished first.
                    let _ = end.recv_timeout(Duration::from_secs(60));
                }
                let _ = over.send(());
                std::thread::sleep(Duration::from_secs(3));
                std::process::exit(0);
            });
            self.window.set_visible(false);
            let _ = done.recv();
        }

        /// Hands the answer of ANAF to the assistant; nothing when the user closed its window.
        fn anaf_said(&mut self, answer: Option<&str>) {
            self.anaf = None;
            let detail = serde_json::to_string(&answer).unwrap_or_else(|_| "null".to_owned());
            let _ = self.view.evaluate_script(&format!(
                "dispatchEvent(new CustomEvent('anaf', {{ detail: {detail} }}))"
            ));
            self.front();
        }

        fn page(&mut self, text: &str, events: &EventLoopWindowTarget<Told>) -> bool {
            match said(text) {
                Some(Said::Anaf { page, back }) => {
                    // The windows that are open at the same time share what they know.
                    self.anaf = None;
                    self.anaf = anaf_window(events, &self.told, &mut self.context, &page, back);
                    if self.anaf.is_none() {
                        self.anaf_said(None);
                    }
                }
                Some(Said::Ready) => {
                    self.ready = true;
                    self.draw();
                }
                Some(Said::Theme { dark }) => {
                    self.place.dark = Some(dark);
                    self.window.set_theme(Some(theme(dark)));
                    self.window.set_background_color(Some(ground(dark)));
                    let _ = self.view.set_background_color(ground(dark));
                    self.place.write(&self.file);
                }
                Some(Said::Busy) => self.asked = None,
                Some(Said::Close) => return self.close(),
                Some(Said::Open(at)) => {
                    if let Some(file) = self.files.saved(at) {
                        if !only_a_paper(&file) {
                            return self.page(&format!("folder:{at}"), events);
                        }
                        open_outside(file.as_os_str());
                    }
                }
                Some(Said::Folder(at)) => {
                    if let Some(file) = self.files.saved(at) {
                        let mut select = std::ffi::OsString::from("/select,");
                        select.push(file);
                        let _ = Command::new("explorer.exe").arg(select).spawn();
                    }
                }
                None => {}
            }
            false
        }
    }

    fn show(events: EventLoop<Told>, mut shown: Shown) -> Result<(), Failed> {
        events.run(move |event, windows, flow| {
            *flow = if shown.drawn {
                ControlFlow::Wait
            } else {
                ControlFlow::WaitUntil(shown.waited)
            };
            let over = match event {
                // A page that says nothing is shown all the same: it can hold a message.
                Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                    shown.draw();
                    false
                }
                Event::UserEvent(told) => match told {
                    Told::Front => {
                        shown.drawn = true;
                        shown.front();
                        false
                    }
                    Told::Page(text) => shown.page(&text, windows),
                    Told::Anaf(answer) => {
                        shown.anaf_said(Some(&answer));
                        false
                    }
                    Told::Title(title) => {
                        shown.window.set_title(&title);
                        false
                    }
                    Told::Outside(url) => {
                        if url.starts_with("https://") || url.starts_with("http://") {
                            open_outside(url.as_ref());
                        }
                        false
                    }
                    Told::Ended(error) => {
                        shown.behind.stop = None;
                        shown.place.write(&shown.file);
                        if let Some(error) = error {
                            shown.window.set_visible(false);
                            tell(&format!("Programul s-a oprit.\n\n{error}"));
                        }
                        true
                    }
                },
                Event::WindowEvent {
                    window_id, event, ..
                } if window_id != shown.window.id() => {
                    if matches!(event, WindowEvent::CloseRequested)
                        && shown
                            .anaf
                            .as_ref()
                            .is_some_and(|(w, _)| w.id() == window_id)
                    {
                        shown.anaf_said(None);
                    }
                    false
                }
                Event::WindowEvent { event, .. } => match event {
                    WindowEvent::CloseRequested => shown.closing() && shown.close(),
                    WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                        shown.moved();
                        false
                    }
                    WindowEvent::Destroyed => true,
                    _ => false,
                },
                _ => false,
            };
            if over {
                shown.finish();
                *flow = ControlFlow::Exit;
            }
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_window_opens_where_it_was_only_when_a_screen_is_there() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("fereastra.json");
        let screens = [(0, 0, 1920, 1080), (1920, 0, 1280, 1024)];
        assert!(
            !Place::read(&file).seen(&screens),
            "the first start has no place"
        );
        let second = Place {
            x: 2000,
            y: 40,
            dark: Some(true),
            ..Place::default()
        };
        second.write(&file);
        let read = Place::read(&file);
        assert_eq!(read, second);
        assert!(read.seen(&screens));
        assert!(!read.seen(&screens[..1]), "that screen is gone");
        let high = Place { y: -400, ..second };
        assert!(!high.seen(&screens), "its title bar cannot be reached");
        fs::write(&file, "{ broken").unwrap();
        assert_eq!(Place::read(&file), Place::default());
    }

    #[test]
    fn the_page_can_only_say_what_the_window_knows() {
        assert_eq!(said("dark"), Some(Said::Theme { dark: true }));
        assert_eq!(said("open:3"), Some(Said::Open(3)));
        assert_eq!(said("folder:0"), Some(Said::Folder(0)));
        for wrong in ["open:C:\\Windows\\notepad.exe", "open:-1", "run:1", ""] {
            assert_eq!(said(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn only_the_authorisation_of_anaf_opens_beside_the_program() {
        let page = "https://logincert.anaf.ro/anaf-oauth2/v1/authorize?client_id=1&state=2";
        let back = "https://localhost:9002/callback";
        assert_eq!(
            said(&format!("anaf:{back}|{page}")),
            Some(Said::Anaf {
                page: page.to_owned(),
                back: back.to_owned()
            })
        );
        for wrong in [
            "anaf:https://localhost:9002/callback|https://logincert.anaf.ro.rau.example/authorize?",
            "anaf:https://localhost:9002/callback|file:///C:/Windows/win.ini",
            "anaf:http://localhost/|https://logincert.anaf.ro/anaf-oauth2/v1/authorize?x=1",
            "anaf:",
        ] {
            assert_eq!(said(wrong), None, "{wrong}");
        }
        assert!(sent_back(
            back,
            "https://localhost:9002/callback?code=a&state=b"
        ));
        for other in [
            "https://localhost:9002/callbackx?code=a",
            "https://logincert.anaf.ro/my.policy",
        ] {
            assert!(!sent_back(back, other), "{other}");
        }
    }

    #[test]
    fn a_program_among_the_files_is_shown_and_not_started() {
        for name in [
            "a.exe",
            "A.EXE",
            "x.pdf.lnk",
            "b.Js",
            "c.iso",
            "d.xlsm",
            "e.html",
            "fara",
        ] {
            assert!(!only_a_paper(Path::new(name)), "{name}");
        }
        for name in ["D300.xml", "a.xlsx", "b.PDF"] {
            assert!(only_a_paper(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn only_pages_of_the_program_open_in_its_window() {
        let own = "http://127.0.0.1:7340";
        for url in [
            "http://127.0.0.1:7340",
            "http://127.0.0.1:7340/#cod=A",
            "blob:http://127.0.0.1:7340/1-2",
            "about:blank",
        ] {
            assert!(own_page(own, url), "{url}");
        }
        for url in [
            "http://127.0.0.1:73401/",
            "https://logincert.anaf.ro/",
            "file:///C:/",
            "http://127.0.0.1:7340@altul.ro/",
            "blob:https://altul.ro/1",
        ] {
            assert!(!own_page(own, url), "{url}");
        }
    }

    #[test]
    fn the_choices_of_the_old_window_come_along_once() {
        let user = tempfile::tempdir().unwrap();
        let old = user
            .path()
            .join("TheOSAGA-fereastra/Default/Local Storage/leveldb");
        let profile = user.path().join("LibreConta-fereastra");
        let new = profile.join("EBWebView/Default/Local Storage/leveldb");
        take_old_choices(user.path(), &profile);
        assert!(!new.exists());
        fs::create_dir_all(&old).unwrap();
        for name in ["000005.ldb", "CURRENT", "LOCK"] {
            fs::write(old.join(name), name).unwrap();
        }
        take_old_choices(user.path(), &profile);
        assert!(new.join("000005.ldb").is_file() && !new.join("LOCK").exists());
        fs::write(new.join("CURRENT"), "own").unwrap();
        take_old_choices(user.path(), &profile);
        assert_eq!(fs::read_to_string(new.join("CURRENT")).unwrap(), "own");
        assert!(old.join("LOCK").is_file(), "the old ones stay");
    }
}
