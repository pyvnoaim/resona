# Resona

A small native Spotify player for macOS (Linux and Windows too): Rust, egui/eframe for the UI, librespot for sign-in and playback.
Three skins, each with a dark and a light palette: **Wired** (Lain-style cyber/pixel, the default), **Swiss**
(print grid, huge type, one red rule) and **ASCII** (a teletype printout: every widget is 7-bit characters, Courier).
Others (Y2K, macOS, Phosphor, Brutal) were tried and dropped.

## Build and run

```sh
cargo build --release && ./target/release/resona   # use release: debug decodes audio slowly
cargo test
cargo clippy --all-targets                            # keep it warning-free
./bundle.sh                                           # Resona.app (icon in your accent, Info.plist) into /Applications
./bundle.sh dist                                      # universal Resona.app zipped into target/, not installed
./target/release/resona cli                           # the same player full-screen in the terminal
RESONA_SHOT=x.png ./target/release/resona            # the window 15 s after launch, saved, then quit (README's docs/skins.png)
```

Releases: bump `version` in Cargo.toml, then push the matching `v*` tag (the workflow refuses a mismatch: the
app's update check compares the two). The tag runs `.github/workflows/release.yml` (macOS zip from `bundle.sh dist`, Linux and
Windows binaries); `install.sh` (the README's `curl … | sh`) installs the latest macOS zip.

Needs Spotify Premium (librespot playback). Everything the app keeps lives in `~/.resona/`:

| file | what |
|---|---|
| `client_id` | the client ID of the user's own Spotify developer app (asked for on first launch; `RESONA_CLIENT_ID` overrides) |
| `credentials.json` | librespot sign-in |
| `web_refresh_token` | Web API sign-in (mode 0600) |
| `settings` | `key=value`: skin, theme, accent (a name or `#rrggbb`), volume, last open list (never a search), `sort:<list>` (each list's order; newest added first by default), `cli_style`, `shuffle` and `repeat` (as last left), `added_to` (playlists you last added to, first in "Add to playlist"), `report_plays=on` (reports plays to Spotify, `plays.rs`: off unless set) |
| `queue` | the play queue, the song in it and how far in (`settings::save_resume`, on every play and pause and on quit): the next launch loads it paused there (`resume`) |
| `unplayable` | track ids Spotify refused to play, one per line |
| `following` | followed artist ids, kept from New releases' last good read, the Follow button and each artist page's follow check (only once the file exists): New releases falls back to it when neither the session nor the Web API answers, the Follow button when its check can't |
| `liked` | liked track ids, one per line: the hearts at startup, refreshed through the session on every launch |
| `lists/` | each playlist and Liked Songs as last loaded, with its version (`api::list_version`: a playlist's revision, a hash of Liked Songs' ids); opening a list asks only the version and shows this copy while it matches; an outdated Liked Songs is patched instead (`liked_delta`: unliked songs dropped, new ones read from the newest page until every liked id is there) |
| `audio/` | librespot's cache of songs played lately, up to 1 GB, oldest dropped first |
| `now-playing` | JSON of the song (`title`, `artist`, `cover` URL, `playing`), rewritten by `controls::media_show` whenever it changes, for other apps (notchroom's record player); stale once Resona quits |

Delete the first two to sign in again (and `liked`, `following` and `lists/` too when switching accounts: they hold that account's hearts, artists and lists).

## Layout

| file | what |
|---|---|
| `src/main.rs` | `App` (UI state), startup, `open_list()` (load a list), `command()` (all playback), the frame loop |
| `src/cli.rs` | `resona cli`: full-screen terminal player (crossterm, drawn by hand; `t` switches a flow-style card and a devboard-style board) on the same engine and the same free functions (`open_list`, `command`, `fetch_lyrics`, `add_to`, …); the songs box can hold the keys (`?`), the playlist picker (`p`), the lyrics (`v`) or, with `f`, a search's artists / albums / playlists or an artist's fans-also-like / shows instead (`Tui::instead`); `z` swaps everything for the playing song (`now_view`: the cover in `▀` half-blocks, two pixels a cell, the lyrics, up next); New releases gets the window's release-day dividers (`lines_of`); `quit_on_hangup` quits when its tab closes (crossterm spins forever on a terminal that's gone, so the music would play on), and log lines stay off its screen (`main`'s `Log`) |
| `src/state.rs` | `State` and the queue: `Source`, `Cmd`, `Repeat`, `start` / `step` / `enqueue` / `set_shuffle` |
| `src/engine.rs` | librespot: `connect()` (sign-in, session, player, event loop), liked-songs and playlist-contents loaders |
| `src/api.rs` | Web API (`get`, `WebAuth`, like, follow, save, create and add to playlist), the session loaders (`session_playlist`, `session_artist`, `session_album`, `session_following`) and the web player's GraphQL queries (`web_query`: `web_search`, `artist_overview`, `web_releases`) |
| `src/ui.rs` | the views: sidebar, track list (with search's filter and cover rows, artist pages' header and rows, New releases' day dividers), player bar, focus view, help overlay, sign-in screen |
| `src/controls.rs` | input: keyboard, macOS menu bar (`muda`), media keys / Now Playing (`souvlaki`) |
| `src/skin.rs` | how things look: `Skin`, `Look` (sizes), `Pal` (colours), fonts, and the drawn widgets |
| `src/update.rs` | the launch check for a newer GitHub release, and the update in place: the release downloaded by the app (counted, for the dialog's bar), then the macOS app in /Applications reruns install.sh on it (`RESONA_ZIP`: install.sh must keep reading it, or it downloads again), Linux and Windows unpack it with tar and rename it over their own binary; then reopen |
| `src/plays.rs` | plays reported to Spotify at each song's end (`Listen` follows the player's events, `report` sends them), so they reach Recently played |
| `src/settings.rs` | reading and writing `~/.resona/settings` and `unplayable` |
| `patches/block/` | block 0.1.6 (via souvlaki and cocoa) with its empty-enum extern static made an opaque struct, a future Rust error; drop it once souvlaki moves off block 0.1 |
| `assets/` | bundled OFL fonts + licenses: DotGothic16 + VT323 (Wired), Archivo regular + extra-bold (Swiss), Courier Prime regular + bold (ASCII) |

The Archivo files are static instances baked from the variable font with fontTools: egui only reads a variable
font's default instance.

## Things that are not obvious

- **Two client IDs.** Playback signs in with librespot's shared client ID (`CLIENT_ID` in engine.rs). The Web API
  uses each user's own developer app (`api::client_id`, from `~/.resona/client_id`): the shared ID gets 24h
  rate-limit bans there, and its old keymaster token endpoint answers 503. No ID is built in: without one the
  window shows a setup screen (`ui::setup`) and the CLI asks in the terminal; nothing connects until it's saved.
  Both sign-ins use `REDIRECT` (`http://127.0.0.1:8898/login`), which must be listed in the developer app's
  settings. No client secret is needed (PKCE). Adding a Web API scope to `SCOPES` forces one new browser sign-in.
- **The Web API is restricted for developer apps**, so several things go through the librespot session instead
  (or the web player's queries, below): playlists you don't own (`Playlist::web_readable` decides), artist pages,
  album pages, search, followed artists. Liked hearts come from
  `~/.resona/liked` at once, then fresh on every launch from `load_liked`: Liked Songs resolved as a playback
  context (`spotify:user:<id>:collection`), every id in one session request. The old "are these liked?" lookup
  (`/me/tracks/contains`) was 403; its replacement, `GET /me/library/contains?uris=…` (songs and artists mixed, one
  bool each), works (checked October 2026): the artist page's Follow button asks it (`api::is_followed`) and falls
  back to `following`. Hearts don't: a list's worth would be a Web API burst, and `load_liked` refreshes them every launch.
- **Sort:** songs keep when they were added (`Track.added`, never shown) and their list position (`pos`); every
  loader hands songs to `State::add_tracks`, which numbers and sorts them. Lists without dates ignore the sort.
- **Refused songs:** librespot reports `Unavailable` for failed *preloads* too; only a failure of the playing track
  counts, and any failed load (a lost audio key, a CDN hiccup) comes that way too, so `api::refused` asks the
  metadata first: only a song with no files and no stand-in is marked; a passing failure gets one more try, and a
  second failure stops with a note instead of skipping on (Spotify withholding audio keys would fail every song).
  Refused songs are skipped in the direction you were going and faded in lists; clicking one retries it.
- **One way to drive playback:** buttons, media keys, the menu bar and the keyboard all call `command()` (the CLI too).
  The menu bar owns the ⌘ shortcuts (`keys()` skips them when the menu exists, or they'd fire twice). Plain-key
  shortcuts (Space, S, R, …) are only named in menu titles: as menu key equivalents they'd fire while typing.
- **One cursor:** `App.pane` / `side` / `row` is the highlighted row. Arrows (J/K), PgUp/PgDn, Home/End move it,
  Tab switches sidebar and songs, Enter opens or plays; moving the mouse over a row moves it too, so hover and
  keyboard never disagree and Q / L act on that one row. `raw_input_hook` keeps Tab from egui: a widget it
  focused would swallow the plain-key shortcuts.
- **Mouse cursor:** `show_cursor` sets the `NSCursor` itself each frame; the hand egui asks for through winit's
  cursor rects did not show on macOS 27.
- **Queue:** `queue` is the list being played (shuffled or not), `base` its original order, `queued` the hand-added
  songs right after `qi`. `Source::Queue` is drawn straight from the queue, not loaded: only the `queued` songs (the playing song and the rest of its list play on but aren't the queue). In the Queue view, Q / `a` / the song menu take a song out (`State::queue_row`), Play next moves it to the front, and ⇧Q (CLI `X`) clears it all (`clear_queue`). Shuffle is our own
  (`spread_shuffle`): each artist's songs are spaced evenly through the queue; switched on with nothing playing,
  it starts the open list. A list played before it finished loading keeps filling the queue as the rest arrives
  (`add_tracks` → `grow_queue`), or it would end where the loading was.
- **Rate limits:** `api::get` retries short `retry-after` waits and turns anything over 60s into an error.
  librespot has its own limiter too: 300 session requests per 30 s, then 10/s, shared with playback. Session
  loaders go through `api::patient` (waits it out) and `session_playlist` paces itself past 200 songs; a starved
  player reports a playable song as `Unavailable`.
- **Spotify's February 2026 Web API changes:** saving and liking go through `/me/library` (by URI), playlist
  contents through `/playlists/{id}/items`, new playlists through `POST /me/playlists`, search pages are 10.
  Check the changelog before adding an endpoint.
- **Session playlists** are read page by page (`/playlist/v2/playlist/{id}?from=&length=`): librespot's
  `Playlist::get` returns only the first part of a long list.
  Developer apps get day-long bans for bursts, so startup stays small: playlists and Liked Songs only; what's in
  each playlist (`load_members`) waits for the first "Add to playlist" menu. A failed library load is shown, not
  fatal: playback runs on librespot and keeps working through a ban, and the sidebar falls back to the session's
  rootlist (`session_playlists`: only uploaded covers, mosaics are rebuilt from each list's first albums by
  `session_mosaic`; every list then opens through the session).
- **Song radio** (`Source::Radio`): built from the song's artist (`api::artist_radio`): the song, then the top
  songs of its artist and nine of its "Fans also like" (`artist_overview`), spread by artist. Spotify's own radio
  (`inspiredby-mix`, and `radio-apollo` gives the same list) follows your listening more than the song, so it's
  only the fallback when the overview query doesn't answer (`api::radio_playlist`, opened like any session
  playlist). The Web API's recommendations are closed to developer apps.
- **Playlist radio** (`Source::ListRadio`, a playlist page's Radio, the CLI's `I`): `api::list_radio` from the
  open list's songs (else its first 100, read through the session): its four most common lead artists, three
  of each one's "Fans also like", five top songs each and eight of the playlist's own, spread by artist
  (`radio_mix`, shared with song radio). No fallback: `inspiredby-mix` takes no playlist seed (checked December 2026).
- **New releases** (`Source::NewReleases`): followed artists from the session (`session_following`: your
  profile's following list, so it works through a ban), else the Web API (`GET /me/following`, scope
  `user-follow-read`), else `following`; then which of each artist's albums and singles are under two weeks old,
  from the web player's discography query (`web_releases`, one request per artist; else through the session, read
  newest first only until one is older), and their songs through the session (`session_new_releases`).
  `Track.added` is the release day: the window draws a dated divider where it changes (`skin::divider`), so this
  list lays out every row instead of `show_rows`. It has no `key`, so it's never the list reopened at launch: that
  would be a burst at startup.
- **Daylist** (`api::DAYLIST`): Spotify's own, one playlist id for every account, filled in for whoever the
  session signs in as; opened through the session like any list Spotify made (`main`'s `foreign`). Its title
  changes through the day (`State.daylist`, read at launch and on every open by `engine::daylist_title`); the
  sidebar row shows its weekday part (`api::day_part`). Like a visited list, it's never reopened at launch.
- **The web player's queries** (`api::web_query`): private GraphQL on `api-partner.spotify.com`, signed in with the
  session's login5 and client tokens, so no developer-app call and no developer-app ban. Each has a fixed
  persisted-query hash; if one stops answering for good, take the current hash from the web player. Every caller
  has a fallback or leaves its extra out.
- **Artist pages:** `queryArtistOverview` (`artist_overview`: monthly listeners, followers, "Fans also like", and
  the next shows: the first 10 by date plus a total, near-you ones first) and `queryArtistDiscographyAll`
  (`web_releases`: every release in one request, instead of one session read each). Popularity (0–100, a score,
  not a count) is in the session's artist record; the session's own `related` list is empty. When a query doesn't
  answer, the page leaves its numbers, related artists and shows out, and releases fall back to the session
  (`session_releases`). The page's Shuffle (the CLI's `S`) plays every song on those releases, not just the 20 shown
  (`shuffle_list`): those start at once, the rest are shuffled in as `api::artist_songs` reads them (one copy per
  song name, paced past 200 requests: ~30 s for a long discography) through `State::grow_queue`.
- **Search** goes through the web player's `searchDesktop` query (`api::web_search`): 50 songs plus 50 each of
  artists, albums and playlists in one request, kept in `State.found` and filtered on the page (All / Songs /
  Artists / Albums / Playlists; the CLI steps through them with `f`). If it doesn't answer, the Web API's search
  (songs only, pages of 10, at most 5: newer developer apps get a lower page-size cap). A playlist opened from the
  results isn't in the sidebar: `State.visiting` holds it for its name and owner (`State::playlist`), it opens
  through the session when it isn't yours, and it's never saved as the list to reopen at launch; its Save button
  (`save_playlist`, `PUT /me/library`) adds it to the sidebar. The last search's results are kept
  (`State.searched`): going back to it doesn't ask again.
- **Repaints:** nothing redraws when idle; 4 fps while playing, 20 fps while the equaliser bars or meter are on
  screen, ~16 fps while a list is loading.
- **Toasts:** `State::say` shows a short note above the player bar (3 s, errors 6 s), one at a time; `enqueue`
  announces itself. The CLI shows the same note in its status line while it lasts.
- **Accent colours** (`skin::Accent`): red is each skin's own; the others are swapped into every palette by
  `tinted` (text on the accent goes black or white), all built once in `pal_of`. `Accent::Custom` is your own
  colour (saved as `accent=#rrggbb`): each skin and theme shows `readable`'s shade of it (pulled toward black or
  white until it stands out 3:1), made on first use in `custom_pal`. In the skin menu, hovering a swatch only
  previews it (`peek_accent`); `kept_accent` is what's saved and what the Dock icon follows. The app icon is drawn in Rust
  (`skin::app_icon`): the Dock icon is repainted on change (`set_app_icon`, AppKit; eframe sets one only at
  startup), and `bundle.sh` takes the icon file's pixels from `resona icon`. The CLI reads the accent at start.
- **Other systems:** the menu bar (`muda`), the cursor fix and the Dock icon are macOS-only (`cfg(target_os =
  "macos")`, and macOS-only dependencies); elsewhere the keyboard handles the Ctrl shortcuts, winit the cursor,
  and `set_app_icon` sets the window icon. Shortcut labels go through `ui::cmd_keys` (⌘ → Ctrl). Media keys:
  macOS, Linux (MPRIS over zbus), in the window and the CLI (`controls::media_controls`, shared; the CLI turns
  the main run loop itself, where macOS delivers them); Windows in the window only, through its HWND
  (`attach_media`; the CLI has no window there).
  `.github/workflows/build.yml` builds all three on every push: the only check that Windows and Linux still compile.
- **Free accounts:** librespot calls `exit(1)` when a non-Premium account signs in, saying why only in its log.
  `main`'s logger (`Log`) catches that error line and tells the user first (`premium_needed`: an alert on macOS,
  the terminal handed back and a line in the CLI, stderr elsewhere).
- **Play reporting** (`plays.rs`, opt-in: `report_plays=on`, since it makes the account look like the desktop app): librespot tells Spotify nothing, so plays never reached Recently played or the
  listening history. At a song's end (heard 30 s or more, or to within 3 s of its length: librespot also ends songs it can't decode) `report` sends what the desktop app does:
  a `RawCoreStream` event in the desktop envelope to `/gabo-receiver-service/v3/events/` (the references also write a
  play-history entry through `herodotus`; it answered 503 every time, and the event alone reached Recently played). Undocumented, copied from StarMusic #185 and materialfy #54: what makes
  it count is the desktop version (`VERSION`) and the song's `audio_id` (`AUDIO_FILES` metadata). A 200 can still drop
  an event (refusals are in the body), so it can fail quietly; three failures in a row show a toast once (`send`). The
  song playing at quit is reported on the way out with any report still on its way (`send_last`, 3 s at most; not when the CLI's tab closes).
- Errors are stored raw in `State.error` (or an error toast's `Notice`) and shown through `short_err()` (full text on hover).

## Conventions

- Keep it small: stdlib and existing deps first, no new abstractions without a second user.
- Mark deliberate shortcuts with a `// ponytail:` comment that names the limit and the upgrade path.
- Non-trivial logic gets one small `#[test]` next to it.
- Every skin must keep working: anything drawn goes through `skin.rs`, and `skin::every_skin_lays_out_text_in_every_font`
  catches a font that fails to load. ASCII draws its frames, bars and covers as text (`char_box`, `char_bar`,
  `char_cover`: the real art turned into characters; `char_scroll` letters over egui's unseen scrollbar) and never shows an image.
