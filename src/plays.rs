//! Plays reported to Spotify, so songs heard here land in Recently played and the account's listening history
//! like the official app's. librespot plays without telling anyone; at each song's end this sends what the
//! desktop app sends: a `RawCoreStream` event to the event service (gabo). Not a public API: the shape is
//! StarMusic #185's and materialfy #54's (both seen working in November 2026), and it describes this client as
//! desktop 1.2.96, which is the part that makes plays count. Spotify answers 200 even to events it drops, so a
//! quiet stop is how this breaks. Opt-in (`report_plays=on` in ~/.resona/settings): the account carries the risk
//! of looking like the desktop app.

use std::{
    hash::{BuildHasher, Hasher},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use librespot::{
    core::{FileId, SpotifyUri, session::Session},
    metadata::audio::{AudioFileFormat, AudioItem},
    protocol::extension_kind::ExtensionKind,
};
use protobuf::{CodedInputStream, CodedOutputStream, rt::WireType};

const VERSION: &str = "1.2.96.518";
const VERSION_CODE: i64 = 129600518;
const CORE_VERSION: i64 = 6005400000002005;
const SDK: &str = "0.9.4-rl-essopt-loginsend-onlinesend-bcdsend-heartbeat300.0s/30.0s-modern-payload125kB-batch100";

/// The file the player streamed and its format's name.
type File = Option<(FileId, &'static str)>;

/// One song heard, as reported.
#[derive(Debug, Clone, PartialEq)]
pub struct Play {
    pub uri: String,
    /// The list it played from (`spotify:playlist:…`, the collection, …), else the song itself.
    pub context: String,
    pub shuffle: bool,
    pub started_ms: i64,
    pub ended_ms: i64,
    pub played_ms: u32,
    /// It ran to its end (not skipped or stopped).
    pub done: bool,
    /// The file the player streamed and its format, when the player said (`TrackChanged`).
    pub file: File,
    /// The song's length, from the same event (0 when it didn't come).
    pub duration_ms: u32,
}

struct Current { play: Play, played: u64, since: Option<Instant> }

/// Follows the player's events and hands back each finished song worth reporting: heard 30 s or more, or to
/// its end, as Spotify counts a stream.
#[derive(Default)]
pub struct Listen { cur: Option<Current>, file: Option<(String, File, u32)> }

impl Listen {
    /// The player started or resumed `uri`; a different song than the last finishes that one.
    /// `context` is asked only when a new song starts.
    pub fn playing(&mut self, uri: &str, at: Instant, context: impl FnOnce() -> (String, bool)) -> Option<Play> {
        let done = if self.cur.as_ref().is_some_and(|c| c.play.uri != uri) { self.finish(at, false) } else { None };
        if self.cur.is_none() {
            let (context, shuffle) = context();
            let (file, duration_ms) = self.file.as_ref().filter(|f| f.0 == uri).map_or((None, 0), |f| (f.1, f.2));
            let play = Play { uri: uri.into(), context, shuffle, started_ms: now_ms(), ended_ms: 0, played_ms: 0, done: false, file, duration_ms };
            self.cur = Some(Current { play, played: 0, since: None });
        }
        let c = self.cur.as_mut().unwrap();
        if let Some(t) = c.since { c.played += at.duration_since(t).as_millis() as u64 }
        c.since = Some(at);
        done
    }

    pub fn paused(&mut self, at: Instant) {
        if let Some(c) = &mut self.cur && let Some(t) = c.since.take() { c.played += at.duration_since(t).as_millis() as u64 }
    }

    /// The player loads a song (another, or this one again) or stops: the current one ends here, unfinished.
    pub fn left(&mut self, at: Instant) -> Option<Play> { self.finish(at, false) }

    /// `uri` played to its end.
    pub fn ended(&mut self, uri: &str, at: Instant) -> Option<Play> {
        if self.cur.as_ref().is_some_and(|c| c.play.uri == uri) { self.finish(at, true) } else { None }
    }

    /// The file librespot picked for the song it's about to play: the first of its own order (160 kbps first)
    /// that the song has.
    pub fn track(&mut self, item: &AudioItem) {
        use AudioFileFormat::*;
        let order = [(OGG_VORBIS_160, "Vorbis 160 kbps"), (MP3_160, "MP3 160 kbps"), (OGG_VORBIS_96, "Vorbis 96 kbps"),
            (MP3_96, "MP3 96 kbps"), (MP3_256, "MP3 256 kbps"), (OGG_VORBIS_320, "Vorbis 320 kbps"), (MP3_320, "MP3 320 kbps")];
        let file = order.iter().find_map(|(f, name)| item.files.get(f).map(|id| (*id, *name)));
        self.file = Some((item.uri.clone(), file, item.duration_ms));
    }

    fn finish(&mut self, at: Instant, done: bool) -> Option<Play> {
        let Current { mut play, mut played, since } = self.cur.take()?;
        if let Some(t) = since { played += at.duration_since(t).as_millis() as u64 }
        // librespot also ends a song it can't decode, so the end counts only near the song's real length.
        let done = done && play.duration_ms > 0 && played + 3000 >= play.duration_ms as u64;
        (play.played_ms, play.ended_ms, play.done) = (played.min(i32::MAX as u64) as u32, now_ms(), done);
        (play.uri.starts_with("spotify:track:") && (done || played >= 30_000)).then_some(play)
    }
}

/// The context of a list as Spotify names it, for `Source`s that are one.
pub fn context_of(src: Option<&crate::state::Source>, user: &str, song: &str) -> String {
    use crate::state::Source;
    match src {
        Some(Source::Liked) => format!("spotify:user:{user}:collection"),
        Some(Source::Playlist(id)) => format!("spotify:playlist:{id}"),
        Some(Source::Album { id, .. }) => format!("spotify:album:{id}"),
        Some(Source::Artist { id, .. }) => format!("spotify:artist:{id}"),
        _ => song.into(),
    }
}

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
/// Reports still on their way, for quitting to wait on.
static PENDING: AtomicUsize = AtomicUsize::new(0);

/// Reports `play` in the background; three failures in a row say so once, since a stop is otherwise silent.
pub fn send(session: Session, play: Play, state: crate::Shared, ctx: eframe::egui::Context) {
    static FAILED: AtomicU32 = AtomicU32::new(0); // in a row
    if !on() { return }
    PENDING.fetch_add(1, Ordering::Relaxed);
    tokio::spawn(async move {
        match logged(session, play).await {
            None => FAILED.store(0, Ordering::Relaxed),
            Some(err) => if FAILED.fetch_add(1, Ordering::Relaxed) + 1 == 3 {
                state.lock().unwrap().say(format!("Plays aren't reaching your Spotify history: {err}"), true);
                ctx.request_repaint();
            },
        }
        PENDING.fetch_sub(1, Ordering::Relaxed);
    });
}

/// On quit: the song playing now, and any report still on its way (a song skipped just before), sent before
/// the app goes (3 s at most).
pub fn send_last(rt: &tokio::runtime::Handle, session: Session, state: &crate::Shared) {
    let last = state.lock().unwrap().listen.left(Instant::now()).filter(|_| on());
    // The timer is made inside block_on: outside a runtime it has no clock to run on, and panics.
    rt.block_on(async {
        let all = async {
            if let Some(play) = last { logged(session, play).await; }
            while PENDING.load(Ordering::Relaxed) > 0 { tokio::time::sleep(std::time::Duration::from_millis(50)).await }
        };
        if tokio::time::timeout(std::time::Duration::from_secs(3), all).await.is_err() {
            log::warn!("Reporting a play: no answer within 3 s of quitting");
        }
    });
}

/// `report`, with the outcome in the log; the error, if any.
async fn logged(session: Session, play: Play) -> Option<String> {
    let uri = play.uri.clone();
    match report(session, play).await {
        Ok(()) => { log::info!("Reported a play: {uri}"); None }
        Err(err) => { log::warn!("{err}"); Some(err) }
    }
}

/// `report_plays=on` in settings.
fn on() -> bool { crate::settings::setting("report_plays").as_deref() == Some("on") }

/// Sends one play: a `RawCoreStream` event, which puts it in Recently played.
pub async fn report(session: Session, p: Play) -> Result<(), String> {
    // Without the song's audio id the event is taken (200) but never shows in the history.
    let uri = SpotifyUri::from_uri(&p.uri).map_err(|e| e.to_string())?;
    let audio = session.spclient().get_metadata(ExtensionKind::AUDIO_FILES, &uri).await.ok().and_then(|b| field(&b, 4));
    let event = envelope(&session, "RawCoreStream", &raw_core_stream(&p, audio.as_deref()));
    let back = post(&session, "/gabo-receiver-service/v3/events/", &msg(|o| o.write_bytes(1, &event))).await?;
    // ponytail: no play-history entry (herodotus, which both references also send): it answered 503 every time
    // in December 2026, and the event alone put the song in Recently played. Add it back if plays stop showing.
    if field(&back, 1).is_some() { return Err("Spotify refused the play".into()) }
    Ok(())
}

async fn post(session: &Session, path: &str, body: &[u8]) -> Result<Vec<u8>, String> {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(reqwest::header::CONTENT_TYPE, reqwest::header::HeaderValue::from_static("application/x-protobuf"));
    let r = session.spclient().request(&reqwest::Method::POST, path, Some(headers), Some(body)).await;
    r.map(|b| b.to_vec()).map_err(|e| format!("Reporting a play ({path}): {e}"))
}

fn raw_core_stream(p: &Play, audio_id: Option<&[u8]>) -> Vec<u8> {
    let kind = source(&p.context);
    let reason_end = if p.done { "trackdone" } else { "endplay" };
    msg(|o| {
        o.write_bytes(1, &random(16))?;
        o.write_bytes(2, &[0; 16])?;
        o.write_string(3, "")?;
        if let Some((id, _)) = &p.file { o.write_bytes(4, &id.0)? }
        o.write_string(5, "audio")?;
        o.write_string(9, kind)?;
        o.write_string(10, "clickrow")?;
        o.write_string(11, kind)?;
        o.write_string(12, reason_end)?;
        o.write_int64(13, p.started_ms)?;
        o.write_int32(14, p.played_ms as i32)?;
        o.write_int32(15, p.played_ms as i32)?;
        for f in [16, 17, 19, 40, 46, 50, 51, 67] { o.write_int32(f, 0)? }
        o.write_bool(20, false)?;
        o.write_bool(21, p.shuffle)?;
        if let Some((_, format)) = &p.file { o.write_string(22, format)? }
        o.write_string(23, &p.context)?;
        o.write_string(24, &p.uri)?;
        o.write_string(25, "")?;
        o.write_bool(26, false)?;
        o.write_bool(27, false)?;
        o.write_string(28, "context")?;
        o.write_string(29, "unknown")?;
        o.write_string(32, "none")?;
        o.write_int64(37, CORE_VERSION)?;
        o.write_string(38, "full")?;
        o.write_bool(39, true)?;
        o.write_bool(42, false)?;
        o.write_bool(43, false)?;
        o.write_string(44, "local")?;
        o.write_string(45, "boombox")?;
        o.write_bytes(53, &random(16))?;
        o.write_int64(56, p.ended_ms)?;
        o.write_string(59, &hex(&app_session()))?;
        if let Some(a) = audio_id { o.write_string(63, &hex(a))? }
        o.write_string(64, "")?;
        o.write_string(69, "boombox")?;
        o.write_string(71, "context-player")?;
        o.write_string(78, "librespot")?;
        o.write_string(79, "librespot")?;
        o.write_string(80, "computer")
    })
}

/// The event in the desktop app's envelope: its name, the message and the context fragments that say who sent it.
fn envelope(session: &Session, name: &str, message: &[u8]) -> Vec<u8> {
    let platform = match std::env::consts::OS { "macos" => "osx", os => os };
    let device = session.device_id().to_string();
    let install: Vec<u8> = unhex(&device.replace('-', "")).into_iter().take(16).collect();
    let now = now_ms();
    let fragments: [(&str, Vec<u8>); 9] = [
        ("message", message.to_vec()),
        ("context_client_id", msg(|o| o.write_bytes(1, &unhex(&session.client_id())))),
        ("context_installation_id", msg(|o| o.write_bytes(1, &install))),
        ("context_application_desktop", msg(|o| { o.write_string(1, VERSION)?; o.write_int64(2, VERSION_CODE)?; o.write_bytes(3, &app_session()) })),
        ("context_device_desktop", msg(|o| { o.write_string(1, platform)?; o.write_string(4, &device) })),
        ("context_time", msg(|o| o.write_int64(1, now))),
        ("context_monotonic_clock", msg(|o| { o.write_int64(1, 1)?; o.write_int64(2, uptime_ms()) })),
        ("context_sdk", msg(|o| { o.write_string(1, SDK)?; o.write_string(2, "cpp") })),
        ("context_client_context_id", vec![]),
    ];
    msg(|o| {
        o.write_string(2, name)?;
        for (name, data) in &fragments { o.write_bytes(3, &msg(|f| { f.write_string(1, name)?; f.write_bytes(2, data) }))? }
        o.write_bytes(4, &sequence_id())?;
        o.write_int64(5, next_sequence())
    })
}

/// How Spotify names a context's kind: `collection` for Liked Songs, else the URI's (`playlist`, `album`, …).
fn source(context: &str) -> &str {
    if context.ends_with(":collection") { return "collection" }
    context.split(':').nth(1).unwrap_or("unknown")
}

fn msg(write: impl FnOnce(&mut CodedOutputStream) -> protobuf::Result<()>) -> Vec<u8> {
    let mut v = vec![];
    let mut o = CodedOutputStream::vec(&mut v);
    write(&mut o).and_then(|_| o.flush()).expect("writing to a Vec");
    drop(o);
    v
}

/// The first length-delimited field `n` of a protobuf message.
fn field(buf: &[u8], n: u32) -> Option<Vec<u8>> {
    let mut i = CodedInputStream::from_bytes(buf);
    while let Some(tag) = i.read_raw_tag_or_eof().ok()? {
        let wire = WireType::new(tag & 7)?;
        if tag >> 3 == n && wire == WireType::LengthDelimited { return i.read_bytes().ok() }
        i.skip_field(wire).ok()?;
    }
    None
}

fn now_ms() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64) }

fn started() -> Instant { static AT: std::sync::OnceLock<Instant> = std::sync::OnceLock::new(); *AT.get_or_init(Instant::now) }
fn uptime_ms() -> i64 { started().elapsed().as_millis() as i64 }

/// Random ids for this run: the app session (16 bytes) and the event sequence's id (20).
fn app_session() -> Vec<u8> { static ID: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new(); ID.get_or_init(|| random(16)).clone() }
fn sequence_id() -> Vec<u8> { static ID: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new(); ID.get_or_init(|| random(20)).clone() }

/// Numbered from 1 through the run, as the app's event sender counts.
fn next_sequence() -> i64 {
    static N: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

// ponytail: std's randomly keyed hasher over a counter; fine for ids nobody guesses at, a real RNG if one must be.
fn random(n: usize) -> Vec<u8> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut out = vec![];
    while out.len() < n {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        out.extend(h.finish().to_le_bytes());
    }
    out.truncate(n);
    out
}

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }
fn unhex(s: &str) -> Vec<u8> { (0..s.len() / 2).filter_map(|i| u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()).collect() }

#[test]
fn listens_count_like_spotify() {
    use std::time::Duration;
    let t = Instant::now();
    let ctx = || ("spotify:playlist:p".to_string(), false);
    let mut l = Listen::default();
    assert_eq!(l.playing("spotify:track:a", t, ctx), None);
    l.paused(t + Duration::from_secs(20));
    l.playing("spotify:track:a", t + Duration::from_secs(100), ctx); // a pause doesn't count
    // skipped after 20 + 5 s heard: too short
    assert_eq!(l.left(t + Duration::from_secs(105)), None);
    l.playing("spotify:track:b", t + Duration::from_secs(106), ctx);
    // a different song starting finishes the last one: 40 s heard, unfinished
    let p = l.playing("spotify:track:c", t + Duration::from_secs(146), ctx).unwrap();
    assert_eq!((p.uri.as_str(), p.played_ms, p.done, source(&p.context)), ("spotify:track:b", 40_000, false, "playlist"));
    // a short song to its end counts, but not one librespot ended early (it couldn't decode it)
    assert_eq!(l.ended("spotify:track:c", t + Duration::from_secs(156)), None); // no length known: 10 s is too short
    l.file = Some(("spotify:track:d".into(), None, 12_000));
    l.playing("spotify:track:d", t + Duration::from_secs(200), ctx);
    assert!(l.ended("spotify:track:d", t + Duration::from_secs(211)).unwrap().done);
    l.playing("spotify:track:d", t + Duration::from_secs(300), ctx);
    assert_eq!(l.ended("spotify:track:d", t + Duration::from_secs(302)), None);
    assert_eq!(source("spotify:user:me:collection"), "collection");
    // what was written reads back
    let e = msg(|o| { o.write_string(2, "x")?; o.write_bytes(4, b"id") });
    assert_eq!(field(&e, 4).as_deref(), Some(&b"id"[..]));
}
