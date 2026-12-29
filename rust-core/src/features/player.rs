//! Normalized media-player metadata and controls.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerState {
    pub title: String,
    pub artist: String,
    pub source: String,
    pub paused: bool,
    pub current_seconds: f64,
    pub duration_seconds: f64,
    pub liked: Option<bool>,
}

impl PlayerState {
    pub fn progress(&self) -> f32 {
        if !self.duration_seconds.is_finite()
            || self.duration_seconds <= 0.0
            || !self.current_seconds.is_finite()
        {
            return 0.0;
        }
        (self.current_seconds / self.duration_seconds).clamp(0.0, 1.0) as f32
    }

    pub fn seek_target(&self, requested_seconds: f64) -> Option<f64> {
        if !self.duration_seconds.is_finite()
            || self.duration_seconds <= 0.0
            || !requested_seconds.is_finite()
        {
            return None;
        }
        Some(requested_seconds.clamp(0.0, self.duration_seconds))
    }

    pub fn normalize(&mut self) {
        self.title = clean_text(&self.title, 300);
        self.artist = clean_text(&self.artist, 200);
        self.source = clean_text(&self.source, 80);
        if !self.duration_seconds.is_finite() || self.duration_seconds < 0.0 {
            self.duration_seconds = 0.0;
        }
        if !self.current_seconds.is_finite() || self.current_seconds < 0.0 {
            self.current_seconds = 0.0;
        }
        if self.duration_seconds > 0.0 {
            self.current_seconds = self.current_seconds.min(self.duration_seconds);
        }
    }
}

fn clean_text(value: &str, max: usize) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn media_progress_and_seek_are_clamped() {
        let mut player = PlayerState {
            title: " Track ".into(),
            artist: "Artist".into(),
            source: "Yandex".into(),
            paused: false,
            current_seconds: 110.0,
            duration_seconds: 100.0,
            liked: Some(true),
        };
        player.normalize();
        assert_eq!(player.title, "Track");
        assert_eq!(player.current_seconds, 100.0);
        assert_eq!(player.progress(), 1.0);
        assert_eq!(player.seek_target(-2.0), Some(0.0));
        assert_eq!(player.seek_target(120.0), Some(100.0));
    }
}
