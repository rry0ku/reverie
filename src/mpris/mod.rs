//! MPRIS2 D-Bus integration (`org.mpris.MediaPlayer2.reverie`).
//!
//! Exposes `MediaPlayer2`, `Player`, `TrackList`, and `Playlists` on a background
//! thread with a single-threaded Tokio runtime. If D-Bus is unavailable, the handle
//! degrades silently so `reverie` continues running without MPRIS.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Instant;

use mpris_server::zbus::{Result as ZbusResult, fdo};
use mpris_server::{
    LoopStatus, Metadata, PlaybackRate, PlaybackStatus as MprisPlaybackStatus, Playlist,
    PlaylistId, PlaylistOrdering, PlaylistsInterface, PlayerInterface, Property, RootInterface,
    Server, Signal, Time, TrackId, TrackListInterface, Uri, Volume,
};
use tokio::sync::mpsc as tokio_mpsc;

use crate::player::{PlaybackStatus, RepeatMode};

const BUS_NAME_SUFFIX: &str = "reverie";
const IDENTITY: &str = "Reverie";
const DESKTOP_ENTRY: &str = "reverie";
const MIN_RATE: f64 = 0.25;
const MAX_RATE: f64 = 4.0;

const SUPPORTED_MIME_TYPES: &[&str] = &[
    "audio/mpeg",
    "audio/flac",
    "audio/ogg",
    "audio/opus",
    "audio/mp4",
    "audio/aac",
    "audio/wav",
    "audio/x-wav",
    "audio/webm",
    "audio/x-matroska",
];

/// Track data exposed over MPRIS2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MprisTrackInfo {
    pub id: String,
    pub path: PathBuf,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    pub track_number: Option<u32>,
    pub duration_us: i64,
    pub file_url: String,
    pub cover_art_url: Option<String>,
}

/// Playlist entry exposed over MPRIS2 (populated in Stage 7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MprisPlaylistInfo {
    pub id: String,
    pub name: String,
    pub active: bool,
}

/// Snapshot of player state shared with the D-Bus thread.
#[derive(Debug, Clone)]
pub struct MprisSnapshot {
    pub status: PlaybackStatus,
    pub position_us: i64,
    pub position_updated_at: Instant,
    pub volume: f64,
    pub rate: f64,
    pub repeat: RepeatMode,
    pub shuffle: bool,
    pub current_index: Option<usize>,
    pub tracks: Vec<MprisTrackInfo>,
    pub playlists: Vec<MprisPlaylistInfo>,
}

impl MprisSnapshot {
    pub fn current_track(&self) -> Option<&MprisTrackInfo> {
        self.current_index.and_then(|idx| self.tracks.get(idx))
    }

    pub fn interpolated_position_us(&self) -> i64 {
        let mut pos = self.position_us.max(0);
        if self.status == PlaybackStatus::Playing {
            let elapsed_us = self.position_updated_at.elapsed().as_micros() as f64;
            pos = (pos as f64 + elapsed_us * self.rate.max(0.0)) as i64;
        }
        if let Some(track) = self.current_track() {
            if track.duration_us > 0 {
                pos = pos.min(track.duration_us);
            }
        }
        pos.max(0)
    }

    fn can_go_next(&self) -> bool {
        if self.tracks.is_empty() {
            return false;
        }
        if self.repeat == RepeatMode::All || self.shuffle {
            return true;
        }
        self.current_index
            .map(|idx| idx + 1 < self.tracks.len())
            .unwrap_or(false)
    }

    fn can_go_previous(&self) -> bool {
        !self.tracks.is_empty()
    }

    fn can_play(&self) -> bool {
        !self.tracks.is_empty()
    }

    fn can_pause(&self) -> bool {
        !self.tracks.is_empty()
    }

    fn can_seek(&self) -> bool {
        self.current_track().is_some()
    }
}

/// Commands received from MPRIS2 clients to be applied on the main thread.
#[derive(Debug, Clone, PartialEq)]
pub enum MprisCommand {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    Seek(i64),
    SetPosition {
        track_id: String,
        position_us: i64,
    },
    OpenUri(PathBuf),
    SetVolume(f64),
    SetRate(f64),
    SetLoopStatus(RepeatMode),
    SetShuffle(bool),
    Quit,
    TrackListAdd {
        path: PathBuf,
        after_track: String,
        set_as_current: bool,
    },
    TrackListRemove(String),
    TrackListGoTo(String),
    ActivatePlaylist(String),
}

enum MprisUpdate {
    PropertiesChanged(Vec<Property>),
    Seeked(i64),
    Shutdown,
}

/// Parses a local `file://` URI (percent-decoding `%XX`), rejecting non-local schemes.
pub fn parse_local_file_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path_part = if let Some(after_host) = rest.strip_prefix("localhost/") {
        format!("/{after_host}")
    } else if rest.starts_with('/') {
        rest.to_string()
    } else {
        return None;
    };

    let bytes = percent_decode(path_part.as_bytes())?;
    let decoded = String::from_utf8(bytes).ok()?;
    Some(PathBuf::from(decoded))
}

fn percent_decode(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'%' {
            if i + 2 >= input.len() {
                return None;
            }
            let hi = hex_digit(input[i + 1])?;
            let lo = hex_digit(input[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(input[i]);
            i += 1;
        }
    }
    Some(out)
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn to_mpris_status(status: PlaybackStatus) -> MprisPlaybackStatus {
    match status {
        PlaybackStatus::Playing => MprisPlaybackStatus::Playing,
        PlaybackStatus::Paused => MprisPlaybackStatus::Paused,
        PlaybackStatus::Stopped => MprisPlaybackStatus::Stopped,
    }
}

fn to_loop_status(repeat: RepeatMode) -> LoopStatus {
    match repeat {
        RepeatMode::Off => LoopStatus::None,
        RepeatMode::One => LoopStatus::Track,
        RepeatMode::All => LoopStatus::Playlist,
    }
}

fn from_loop_status(status: LoopStatus) -> RepeatMode {
    match status {
        LoopStatus::None => RepeatMode::Off,
        LoopStatus::Track => RepeatMode::One,
        LoopStatus::Playlist => RepeatMode::All,
    }
}

fn make_track_id(id: &str) -> TrackId {
    TrackId::try_from(id).unwrap_or_else(|_| TrackId::NO_TRACK)
}

fn make_playlist_id(id: &str) -> Option<PlaylistId> {
    PlaylistId::try_from(id).ok()
}

/// Converts a [`MprisTrackInfo`] into an `mpris_server::Metadata` map.
pub fn build_mpris_metadata(track: &MprisTrackInfo) -> Metadata {
    let mut meta = Metadata::new();
    meta.set_trackid(Some(make_track_id(&track.id)));
    meta.set_title(Some(track.title.clone()));
    if let Some(artist) = &track.artist {
        meta.set_artist(Some([artist.as_str()]));
    }
    if let Some(album) = &track.album {
        meta.set_album(Some(album.as_str()));
    }
    if let Some(album_artist) = &track.album_artist {
        meta.set_album_artist(Some([album_artist.as_str()]));
    }
    if let Some(genre) = &track.genre {
        meta.set_genre(Some([genre.as_str()]));
    }
    if let Some(num) = track.track_number {
        meta.set_track_number(Some(num as i32));
    }
    if track.duration_us > 0 {
        meta.set_length(Some(Time::from_micros(track.duration_us)));
    }
    meta.set_url(Some(track.file_url.as_str()));
    if let Some(art_url) = &track.cover_art_url {
        meta.set_art_url(Some(art_url.as_str()));
    }
    meta
}

/// Diffs two snapshots and returns only the MPRIS2 properties that changed.
pub fn diff_properties(prev: &MprisSnapshot, next: &MprisSnapshot) -> Vec<Property> {
    let mut changed = Vec::new();
    if prev.status != next.status {
        changed.push(Property::PlaybackStatus(to_mpris_status(next.status)));
    }
    if prev.repeat != next.repeat {
        changed.push(Property::LoopStatus(to_loop_status(next.repeat)));
    }
    if (prev.rate - next.rate).abs() > f64::EPSILON {
        changed.push(Property::Rate(next.rate));
    }
    if prev.shuffle != next.shuffle {
        changed.push(Property::Shuffle(next.shuffle));
    }
    if (prev.volume - next.volume).abs() > 0.001 {
        changed.push(Property::Volume(next.volume));
    }
    if prev.current_track() != next.current_track() {
        let meta = next
            .current_track()
            .map(build_mpris_metadata)
            .unwrap_or_default();
        changed.push(Property::Metadata(meta));
    }
    if prev.can_go_next() != next.can_go_next() {
        changed.push(Property::CanGoNext(next.can_go_next()));
    }
    if prev.can_go_previous() != next.can_go_previous() {
        changed.push(Property::CanGoPrevious(next.can_go_previous()));
    }
    if prev.can_play() != next.can_play() {
        changed.push(Property::CanPlay(next.can_play()));
    }
    if prev.can_pause() != next.can_pause() {
        changed.push(Property::CanPause(next.can_pause()));
    }
    if prev.can_seek() != next.can_seek() {
        changed.push(Property::CanSeek(next.can_seek()));
    }
    changed
}

struct ReverieMpris {
    state: Arc<RwLock<MprisSnapshot>>,
    cmd_tx: Sender<MprisCommand>,
}

impl ReverieMpris {
    fn read_state(&self) -> Option<std::sync::RwLockReadGuard<'_, MprisSnapshot>> {
        self.state.read().ok()
    }

    fn send(&self, cmd: MprisCommand) {
        let _ = self.cmd_tx.send(cmd);
    }
}

impl RootInterface for ReverieMpris {
    async fn raise(&self) -> fdo::Result<()> {
        Ok(())
    }

    async fn quit(&self) -> fdo::Result<()> {
        self.send(MprisCommand::Quit);
        Ok(())
    }

    async fn can_quit(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn fullscreen(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn set_fullscreen(&self, _fullscreen: bool) -> ZbusResult<()> {
        Ok(())
    }

    async fn can_set_fullscreen(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn can_raise(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn has_track_list(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn identity(&self) -> fdo::Result<String> {
        Ok(IDENTITY.to_string())
    }

    async fn desktop_entry(&self) -> fdo::Result<String> {
        Ok(DESKTOP_ENTRY.to_string())
    }

    async fn supported_uri_schemes(&self) -> fdo::Result<Vec<String>> {
        Ok(vec!["file".to_string()])
    }

    async fn supported_mime_types(&self) -> fdo::Result<Vec<String>> {
        Ok(SUPPORTED_MIME_TYPES.iter().map(|s| (*s).to_string()).collect())
    }
}

impl PlayerInterface for ReverieMpris {
    async fn next(&self) -> fdo::Result<()> {
        self.send(MprisCommand::Next);
        Ok(())
    }

    async fn previous(&self) -> fdo::Result<()> {
        self.send(MprisCommand::Previous);
        Ok(())
    }

    async fn pause(&self) -> fdo::Result<()> {
        self.send(MprisCommand::Pause);
        Ok(())
    }

    async fn play_pause(&self) -> fdo::Result<()> {
        self.send(MprisCommand::PlayPause);
        Ok(())
    }

    async fn stop(&self) -> fdo::Result<()> {
        self.send(MprisCommand::Stop);
        Ok(())
    }

    async fn play(&self) -> fdo::Result<()> {
        self.send(MprisCommand::Play);
        Ok(())
    }

    async fn seek(&self, offset: Time) -> fdo::Result<()> {
        self.send(MprisCommand::Seek(offset.as_micros()));
        Ok(())
    }

    async fn set_position(&self, track_id: TrackId, position: Time) -> fdo::Result<()> {
        self.send(MprisCommand::SetPosition {
            track_id: track_id.as_str().to_string(),
            position_us: position.as_micros(),
        });
        Ok(())
    }

    async fn open_uri(&self, uri: String) -> fdo::Result<()> {
        let Some(path) = parse_local_file_uri(&uri) else {
            return Err(fdo::Error::NotSupported(
                "only local file:// URIs are supported".to_string(),
            ));
        };
        self.send(MprisCommand::OpenUri(path));
        Ok(())
    }

    async fn playback_status(&self) -> fdo::Result<MprisPlaybackStatus> {
        Ok(self
            .read_state()
            .map(|s| to_mpris_status(s.status))
            .unwrap_or(MprisPlaybackStatus::Stopped))
    }

    async fn loop_status(&self) -> fdo::Result<LoopStatus> {
        Ok(self
            .read_state()
            .map(|s| to_loop_status(s.repeat))
            .unwrap_or(LoopStatus::None))
    }

    async fn set_loop_status(&self, loop_status: LoopStatus) -> ZbusResult<()> {
        self.send(MprisCommand::SetLoopStatus(from_loop_status(loop_status)));
        Ok(())
    }

    async fn rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(self.read_state().map(|s| s.rate).unwrap_or(1.0))
    }

    async fn set_rate(&self, rate: PlaybackRate) -> ZbusResult<()> {
        self.send(MprisCommand::SetRate(rate.clamp(MIN_RATE, MAX_RATE)));
        Ok(())
    }

    async fn shuffle(&self) -> fdo::Result<bool> {
        Ok(self.read_state().map(|s| s.shuffle).unwrap_or(false))
    }

    async fn set_shuffle(&self, shuffle: bool) -> ZbusResult<()> {
        self.send(MprisCommand::SetShuffle(shuffle));
        Ok(())
    }

    async fn metadata(&self) -> fdo::Result<Metadata> {
        Ok(self
            .read_state()
            .and_then(|s| s.current_track().map(build_mpris_metadata))
            .unwrap_or_default())
    }

    async fn volume(&self) -> fdo::Result<Volume> {
        Ok(self.read_state().map(|s| s.volume).unwrap_or(1.0))
    }

    async fn set_volume(&self, volume: Volume) -> ZbusResult<()> {
        self.send(MprisCommand::SetVolume(volume.clamp(0.0, 1.0)));
        Ok(())
    }

    async fn position(&self) -> fdo::Result<Time> {
        let us = self
            .read_state()
            .map(|s| s.interpolated_position_us())
            .unwrap_or(0);
        Ok(Time::from_micros(us))
    }

    async fn minimum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(MIN_RATE)
    }

    async fn maximum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(MAX_RATE)
    }

    async fn can_go_next(&self) -> fdo::Result<bool> {
        Ok(self.read_state().map(|s| s.can_go_next()).unwrap_or(false))
    }

    async fn can_go_previous(&self) -> fdo::Result<bool> {
        Ok(self
            .read_state()
            .map(|s| s.can_go_previous())
            .unwrap_or(false))
    }

    async fn can_play(&self) -> fdo::Result<bool> {
        Ok(self.read_state().map(|s| s.can_play()).unwrap_or(false))
    }

    async fn can_pause(&self) -> fdo::Result<bool> {
        Ok(self.read_state().map(|s| s.can_pause()).unwrap_or(false))
    }

    async fn can_seek(&self) -> fdo::Result<bool> {
        Ok(self.read_state().map(|s| s.can_seek()).unwrap_or(false))
    }

    async fn can_control(&self) -> fdo::Result<bool> {
        Ok(true)
    }
}

impl TrackListInterface for ReverieMpris {
    async fn get_tracks_metadata(&self, track_ids: Vec<TrackId>) -> fdo::Result<Vec<Metadata>> {
        let Some(state) = self.read_state() else {
            return Ok(Vec::new());
        };
        let mut out = Vec::with_capacity(track_ids.len());
        for tid in track_ids {
            if let Some(track) = state.tracks.iter().find(|t| t.id == tid.as_str()) {
                out.push(build_mpris_metadata(track));
            }
        }
        Ok(out)
    }

    async fn add_track(
        &self,
        uri: Uri,
        after_track: TrackId,
        set_as_current: bool,
    ) -> fdo::Result<()> {
        let Some(path) = parse_local_file_uri(uri.as_str()) else {
            return Err(fdo::Error::NotSupported(
                "only local file:// URIs are supported".to_string(),
            ));
        };
        self.send(MprisCommand::TrackListAdd {
            path,
            after_track: after_track.as_str().to_string(),
            set_as_current,
        });
        Ok(())
    }

    async fn remove_track(&self, track_id: TrackId) -> fdo::Result<()> {
        self.send(MprisCommand::TrackListRemove(track_id.as_str().to_string()));
        Ok(())
    }

    async fn go_to(&self, track_id: TrackId) -> fdo::Result<()> {
        self.send(MprisCommand::TrackListGoTo(track_id.as_str().to_string()));
        Ok(())
    }

    async fn tracks(&self) -> fdo::Result<Vec<TrackId>> {
        Ok(self
            .read_state()
            .map(|s| s.tracks.iter().map(|t| make_track_id(&t.id)).collect())
            .unwrap_or_default())
    }

    async fn can_edit_tracks(&self) -> fdo::Result<bool> {
        Ok(true)
    }
}

impl PlaylistsInterface for ReverieMpris {
    async fn activate_playlist(&self, playlist_id: PlaylistId) -> fdo::Result<()> {
        self.send(MprisCommand::ActivatePlaylist(
            playlist_id.as_str().to_string(),
        ));
        Ok(())
    }

    async fn get_playlists(
        &self,
        index: u32,
        max_count: u32,
        order: PlaylistOrdering,
        reverse_order: bool,
    ) -> fdo::Result<Vec<Playlist>> {
        let Some(state) = self.read_state() else {
            return Ok(Vec::new());
        };
        let mut items: Vec<&MprisPlaylistInfo> = state.playlists.iter().collect();
        if matches!(order, PlaylistOrdering::Alphabetical) {
            items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        }
        if reverse_order {
            items.reverse();
        }
        let result = items
            .into_iter()
            .skip(index as usize)
            .take(max_count as usize)
            .filter_map(|p| {
                Some(Playlist {
                    id: make_playlist_id(&p.id)?,
                    name: p.name.clone(),
                    icon: Uri::new(),
                })
            })
            .collect();
        Ok(result)
    }

    async fn playlist_count(&self) -> fdo::Result<u32> {
        Ok(self
            .read_state()
            .map(|s| s.playlists.len() as u32)
            .unwrap_or(0))
    }

    async fn orderings(&self) -> fdo::Result<Vec<PlaylistOrdering>> {
        Ok(vec![
            PlaylistOrdering::Alphabetical,
            PlaylistOrdering::UserDefined,
        ])
    }

    async fn active_playlist(&self) -> fdo::Result<Option<Playlist>> {
        let Some(state) = self.read_state() else {
            return Ok(None);
        };
        let active = state.playlists.iter().find(|p| p.active).and_then(|p| {
            Some(Playlist {
                id: make_playlist_id(&p.id)?,
                name: p.name.clone(),
                icon: Uri::new(),
            })
        });
        Ok(active)
    }
}

/// Non-blocking handle to the background MPRIS2 D-Bus server.
pub struct MprisHandle {
    state: Arc<RwLock<MprisSnapshot>>,
    last_snapshot: MprisSnapshot,
    cmd_rx: Receiver<MprisCommand>,
    update_tx: Option<tokio_mpsc::UnboundedSender<MprisUpdate>>,
}

impl MprisHandle {
    /// Starts the MPRIS2 server on a background thread.
    ///
    /// If D-Bus is unavailable, silently degrades to a no-op handle.
    pub fn start(initial: MprisSnapshot) -> Self {
        let state = Arc::new(RwLock::new(initial.clone()));
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (update_tx, mut update_rx) = tokio_mpsc::unbounded_channel();

        let thread_state = Arc::clone(&state);
        thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };

            rt.block_on(async move {
                let adapter = ReverieMpris {
                    state: thread_state,
                    cmd_tx,
                };
                let Ok(server) = Server::new_with_all(BUS_NAME_SUFFIX, adapter).await else {
                    return;
                };

                while let Some(update) = update_rx.recv().await {
                    match update {
                        MprisUpdate::PropertiesChanged(props) => {
                            if !props.is_empty() {
                                let _ = server.properties_changed(props).await;
                            }
                        }
                        MprisUpdate::Seeked(pos_us) => {
                            let _ = server
                                .emit(Signal::Seeked {
                                    position: Time::from_micros(pos_us.max(0)),
                                })
                                .await;
                        }
                        MprisUpdate::Shutdown => break,
                    }
                }
            });
        });

        Self {
            state,
            last_snapshot: initial,
            cmd_rx,
            update_tx: Some(update_tx),
        }
    }

    pub fn try_recv_command(&self) -> Option<MprisCommand> {
        self.cmd_rx.try_recv().ok()
    }

    /// Updates the shared snapshot and emits `PropertiesChanged` for changed fields.
    pub fn sync_state(&mut self, next: MprisSnapshot) {
        if let Ok(mut guard) = self.state.write() {
            *guard = next.clone();
        }
        let changed = diff_properties(&self.last_snapshot, &next);
        self.last_snapshot = next;
        if !changed.is_empty() {
            if let Some(tx) = &self.update_tx {
                let _ = tx.send(MprisUpdate::PropertiesChanged(changed));
            }
        }
    }

    /// Emits an MPRIS2 `Seeked` signal and updates the cached position.
    pub fn emit_seeked(&mut self, position_secs: f64) {
        let pos_us = (position_secs.max(0.0) * 1_000_000.0) as i64;
        let now = Instant::now();
        self.last_snapshot.position_us = pos_us;
        self.last_snapshot.position_updated_at = now;
        if let Ok(mut guard) = self.state.write() {
            guard.position_us = pos_us;
            guard.position_updated_at = now;
        }
        if let Some(tx) = &self.update_tx {
            let _ = tx.send(MprisUpdate::Seeked(pos_us));
        }
    }
}

impl Drop for MprisHandle {
    fn drop(&mut self) {
        if let Some(tx) = self.update_tx.take() {
            let _ = tx.send(MprisUpdate::Shutdown);
        }
    }
}

/// Builds an [`MprisTrackInfo`] with a stable object path derived from queue index.
pub fn track_id_for_index(index: usize) -> String {
    format!("/org/reverie/track/{index}")
}

/// Extracts the queue index from a track ID formatted by [`track_id_for_index`].
pub fn index_from_track_id(track_id: &str) -> Option<usize> {
    track_id.strip_prefix("/org/reverie/track/")?.parse().ok()
}

/// Returns the filename fallback title when a track is not in the library cache.
pub fn fallback_title(path: &Path) -> String {
    path.file_stem()
        .or_else(|| path.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Unknown".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_track(title: &str) -> MprisTrackInfo {
        MprisTrackInfo {
            id: track_id_for_index(0),
            path: PathBuf::from("/music/song.flac"),
            title: title.to_string(),
            artist: Some("Nujabes".to_string()),
            album: Some("Modal Soul".to_string()),
            album_artist: Some("Nujabes".to_string()),
            genre: Some("Hip-Hop".to_string()),
            track_number: Some(3),
            duration_us: 215_000_000,
            file_url: "file:///music/song.flac".to_string(),
            cover_art_url: Some("file:///tmp/cover.jpg".to_string()),
        }
    }

    fn sample_snapshot() -> MprisSnapshot {
        MprisSnapshot {
            status: PlaybackStatus::Paused,
            position_us: 10_000_000,
            position_updated_at: Instant::now(),
            volume: 0.8,
            rate: 1.0,
            repeat: RepeatMode::Off,
            shuffle: false,
            current_index: Some(0),
            tracks: vec![sample_track("Dawn")],
            playlists: Vec::new(),
        }
    }

    #[test]
    fn parse_local_file_uri_handles_local_and_rejects_remote() {
        assert_eq!(
            parse_local_file_uri("file:///home/user/My%20Music/track%201.flac"),
            Some(PathBuf::from("/home/user/My Music/track 1.flac"))
        );
        assert_eq!(
            parse_local_file_uri("file://localhost/tmp/a.mp3"),
            Some(PathBuf::from("/tmp/a.mp3"))
        );
        assert_eq!(parse_local_file_uri("https://example.com/song.mp3"), None);
        assert_eq!(parse_local_file_uri("http://localhost/a.mp3"), None);
        assert_eq!(parse_local_file_uri("file:///bad%2"), None);
    }

    #[test]
    fn build_mpris_metadata_populates_all_fields() {
        let track = sample_track("Dawn");
        let meta = build_mpris_metadata(&track);
        assert_eq!(meta.title(), Some("Dawn"));
        assert_eq!(meta.artist(), Some(vec!["Nujabes".to_string()]));
        assert_eq!(meta.album(), Some("Modal Soul"));
        assert_eq!(meta.album_artist(), Some(vec!["Nujabes".to_string()]));
        assert_eq!(meta.genre(), Some(vec!["Hip-Hop".to_string()]));
        assert_eq!(meta.track_number(), Some(3));
        assert_eq!(meta.length(), Some(Time::from_micros(215_000_000)));
        assert_eq!(meta.url(), Some("file:///music/song.flac".to_string()));
        assert_eq!(meta.art_url(), Some("file:///tmp/cover.jpg".to_string()));
    }

    #[test]
    fn diff_properties_reports_only_changes() {
        let prev = sample_snapshot();
        assert!(diff_properties(&prev, &prev).is_empty());

        let mut next = prev.clone();
        next.status = PlaybackStatus::Playing;
        next.shuffle = true;
        next.volume = 0.5;
        let changed = diff_properties(&prev, &next);
        assert_eq!(changed.len(), 4); // status, shuffle, volume, can_go_next (shuffle enables next)
    }

    #[test]
    fn mpris_handle_starts_gracefully_without_dbus() {
        let mut handle = MprisHandle::start(sample_snapshot());
        assert_eq!(handle.try_recv_command(), None);
        let mut next = sample_snapshot();
        next.status = PlaybackStatus::Playing;
        handle.sync_state(next);
        handle.emit_seeked(12.5);
    }
}
