//! Audio playback backend powered by libmpv2.

use std::path::Path;

use anyhow::{Context, Result, bail};
use libmpv2::Mpv;
use libmpv2::events::Event;
use libmpv2::mpv_end_file_reason;

/// Wrapper around a headless `libmpv2::Mpv` instance for local audio playback.
pub struct Player {
    mpv: Mpv,
}

impl Player {
    /// Initializes libmpv configured for audio-only playback (`vo=null`, `audio-display=no`).
    pub fn new() -> Result<Self> {
        let mpv = Mpv::with_initializer(|init| {
            init.set_option("vo", "null")?;
            init.set_option("audio-display", "no")?;
            init.set_option("terminal", "no")?;
            Ok(())
        })
        .map_err(|err| anyhow::anyhow!("failed to initialize libmpv: {err}"))?;

        Ok(Self { mpv })
    }

    /// Loads and starts playing the given local audio file.
    pub fn play_file(&self, path: &Path) -> Result<()> {
        let path_str = path
            .to_str()
            .context("file path is not valid UTF-8")?;

        self.mpv
            .command("loadfile", &[path_str, "replace"])
            .map_err(|err| anyhow::anyhow!("failed to load '{}': {err}", path.display()))?;

        Ok(())
    }

    /// Blocks until the current file finishes playing, stops, or encounters an error.
    pub fn wait_until_finished(&mut self) -> Result<()> {
        loop {
            match self.mpv.wait_event(0.25) {
                Some(Ok(Event::FileLoaded)) => {}
                Some(Ok(Event::EndFile(reason))) => match reason {
                    mpv_end_file_reason::Error => {
                        bail!("playback ended with an error");
                    }
                    mpv_end_file_reason::Eof
                    | mpv_end_file_reason::Stop
                    | mpv_end_file_reason::Quit
                    | mpv_end_file_reason::Redirect
                    | _ => {
                        return Ok(());
                    }
                },
                Some(Ok(Event::Shutdown)) => return Ok(()),
                Some(Ok(_)) => {}
                Some(Err(err)) => {
                    bail!("mpv event error: {err}");
                }
                None => {}
            }
        }
    }

    #[cfg(test)]
    fn get_property_string(&self, name: &str) -> Result<String> {
        self.mpv
            .get_property::<String>(name)
            .map_err(|err| anyhow::anyhow!("failed to read property '{name}': {err}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_audio_only_options() -> Result<()> {
        let player = Player::new()?;
        assert_eq!(player.get_property_string("vo")?, "null");
        assert_eq!(player.get_property_string("audio-display")?, "no");
        Ok(())
    }
}
