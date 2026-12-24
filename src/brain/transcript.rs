use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use crate::audio::AudioSource;
use crate::brain::speaker::ThemSpeakerLabel;

/// Maximum in-memory retention window (5 minutes). Nothing is written to disk.
pub const TRANSCRIPT_RETENTION: Duration = Duration::from_secs(300);
const ECHO_LOOKBACK_WINDOW: Duration = Duration::from_secs(10);
const RETROACTIVE_ECHO_WINDOW: Duration = Duration::from_secs(6);

/// Speaker source for a transcript entry.
/// Microphone audio is strictly `Me`; system output audio is strictly `Them`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaker {
    Them,
    Me,
}

impl From<AudioSource> for Speaker {
    fn from(src: AudioSource) -> Self {
        match src {
            AudioSource::Them => Self::Them,
            AudioSource::Me => Self::Me,
        }
    }
}

/// Single transcript line shown in the overlay.
#[derive(Debug, Clone)]
pub struct TranscriptItem {
    pub id: u64,
    pub speaker: Speaker,
    pub them_label: Option<ThemSpeakerLabel>,
    pub text: String,
    pub is_final: bool,
    pub timestamp: Instant,
}

/// Purely in-memory rolling 5-minute transcript buffer supporting:
/// - strict Me/Them source separation
/// - mic-echo duplicate text detection and removal
/// - asynchronous `"Speaker 1"` / `"Unknown"` label assignment & live renaming
#[derive(Debug, Default)]
pub struct TranscriptStore {
    items: VecDeque<TranscriptItem>,
    next_id: u64,
    speaker_names: BTreeMap<usize, String>,
    recent_them_phrases: VecDeque<(String, Instant)>,
    pub echo_suppressed_count: usize,
}

impl TranscriptStore {
    pub fn new() -> Self {
        Self {
            items: VecDeque::new(),
            next_id: 1,
            speaker_names: BTreeMap::new(),
            recent_them_phrases: VecDeque::new(),
            echo_suppressed_count: 0,
        }
    }

    pub fn items(&self) -> &VecDeque<TranscriptItem> {
        &self.items
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.speaker_names.clear();
        self.recent_them_phrases.clear();
        self.echo_suppressed_count = 0;
        self.next_id = 1;
    }

    /// Return the display name for a `"Them"` speaker ID (defaults to `"Speaker K"`).
    pub fn speaker_display_name(&self, speaker_id: usize) -> String {
        self.speaker_names
            .get(&speaker_id)
            .cloned()
            .unwrap_or_else(|| format!("Speaker {speaker_id}"))
    }

    /// List all currently known `"Them"` `(speaker_id, display_name)` pairs.
    pub fn known_speakers(&self) -> Vec<(usize, String)> {
        self.speaker_names
            .iter()
            .map(|(&id, name)| (id, name.clone()))
            .collect()
    }

    /// Rename a `"Them"` speaker during the meeting, immediately updating all earlier lines.
    pub fn rename_speaker(&mut self, speaker_id: usize, new_name: &str) {
        let trimmed = new_name.trim();
        let final_name = if trimmed.is_empty() {
            format!("Speaker {speaker_id}")
        } else {
            trimmed.to_string()
        };
        self.speaker_names.insert(speaker_id, final_name);
    }

    /// Reassign or correct a specific `"Them"` line's speaker label (e.g. fixing `"Unknown"` or wrong speaker).
    pub fn reassign_line_speaker(&mut self, turn_id: u64, label: ThemSpeakerLabel) {
        if let ThemSpeakerLabel::Identified { speaker_id, .. } = &label {
            self.speaker_names
                .entry(*speaker_id)
                .or_insert_with(|| format!("Speaker {speaker_id}"));
        }
        if let Some(item) = self.items.iter_mut().find(|it| it.id == turn_id)
            && item.speaker == Speaker::Them
        {
            item.them_label = Some(label);
        }
    }

    /// Allocate and register a new custom speaker slot (e.g. when user corrects an Unknown line).
    pub fn register_next_speaker_id(&mut self) -> usize {
        let next = self
            .speaker_names
            .keys()
            .copied()
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        self.speaker_names
            .insert(next, format!("Speaker {next}"));
        next
    }

    /// Asynchronous callback from the local CPU embedding worker: never delays text or answers.
    pub fn apply_speaker_label(&mut self, turn_id: u64, label: ThemSpeakerLabel) {
        if let ThemSpeakerLabel::Identified { speaker_id, .. } = &label {
            self.speaker_names
                .entry(*speaker_id)
                .or_insert_with(|| format!("Speaker {speaker_id}"));
        }
        if let Some(item) = self.items.iter_mut().find(|it| it.id == turn_id)
            && item.speaker == Speaker::Them
        {
            item.them_label = Some(label);
        }
    }

    pub fn format_them_badge(&self, item: &TranscriptItem) -> String {
        match &item.them_label {
            Some(ThemSpeakerLabel::Identified { speaker_id, .. }) => {
                self.speaker_display_name(*speaker_id)
            }
            Some(ThemSpeakerLabel::Unknown { .. }) => "Unknown".to_string(),
            Some(ThemSpeakerLabel::Pending) | None => "Them".to_string(),
        }
    }

    /// Drop any transcript items older than 5 minutes.
    pub fn prune(&mut self, now: Instant) {
        while let Some(front) = self.items.front() {
            if now.saturating_duration_since(front.timestamp) > TRANSCRIPT_RETENTION {
                self.items.pop_front();
            } else {
                break;
            }
        }
        while let Some((_, ts)) = self.recent_them_phrases.front() {
            if now.saturating_duration_since(*ts) > ECHO_LOOKBACK_WINDOW {
                self.recent_them_phrases.pop_front();
            } else {
                break;
            }
        }
    }

    fn record_them_phrase(&mut self, text: &str, now: Instant) {
        let norm = normalize_text(text);
        if norm.is_empty() {
            return;
        }
        self.recent_them_phrases.push_back((norm, now));
        while self.recent_them_phrases.len() > 24 {
            self.recent_them_phrases.pop_front();
        }
    }

    fn is_echo_of_them(&self, me_text: &str, now: Instant) -> bool {
        let me_norm = normalize_text(me_text);
        if me_norm.is_empty() {
            return false;
        }
        self.recent_them_phrases.iter().any(|(them_norm, ts)| {
            now.saturating_duration_since(*ts) <= ECHO_LOOKBACK_WINDOW
                && texts_match_as_echo(&me_norm, them_norm)
        })
    }

    fn remove_retroactive_me_echoes(&mut self, them_text: &str, now: Instant) {
        let them_norm = normalize_text(them_text);
        if them_norm.is_empty() {
            return;
        }
        let mut removed = 0usize;
        self.items.retain(|item| {
            if item.speaker == Speaker::Me
                && now.saturating_duration_since(item.timestamp) <= RETROACTIVE_ECHO_WINDOW
            {
                let me_norm = normalize_text(&item.text);
                if texts_match_as_echo(&me_norm, &them_norm) {
                    removed += 1;
                    return false;
                }
            }
            true
        });
        self.echo_suppressed_count += removed;
    }

    /// Show interim speech immediately, updating the speaker's active interim entry in place.
    pub fn apply_interim(&mut self, speaker: Speaker, text: String, now: Instant) {
        self.prune(now);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }

        if speaker == Speaker::Them {
            self.record_them_phrase(trimmed, now);
        } else if self.is_echo_of_them(trimmed, now) {
            if let Some(pos) = self
                .items
                .iter()
                .rposition(|item| item.speaker == Speaker::Me && !item.is_final)
            {
                self.items.remove(pos);
            }
            return;
        }

        if let Some(pos) = self
            .items
            .iter()
            .rposition(|item| item.speaker == speaker && !item.is_final)
        {
            self.items[pos].text = trimmed.to_string();
            self.items[pos].timestamp = now;
        } else {
            let id = self.next_id;
            self.next_id = self.next_id.saturating_add(1);
            let them_label = (speaker == Speaker::Them).then_some(ThemSpeakerLabel::Pending);
            self.items.push_back(TranscriptItem {
                id,
                speaker,
                them_label,
                text: trimmed.to_string(),
                is_final: false,
                timestamp: now,
            });
        }
    }

    /// Replace the speaker's active interim entry with the final text (or append a new final item).
    /// Returns `Some((turn_id, committed_text))` unless suppressed as mic speaker echo.
    pub fn apply_final(
        &mut self,
        speaker: Speaker,
        text: String,
        now: Instant,
    ) -> Option<(u64, String)> {
        self.prune(now);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            if let Some(pos) = self
                .items
                .iter()
                .rposition(|item| item.speaker == speaker && !item.is_final)
            {
                self.items.remove(pos);
            }
            return None;
        }

        if speaker == Speaker::Them {
            self.record_them_phrase(trimmed, now);
            self.remove_retroactive_me_echoes(trimmed, now);
        } else if self.is_echo_of_them(trimmed, now) {
            if let Some(pos) = self
                .items
                .iter()
                .rposition(|item| item.speaker == Speaker::Me && !item.is_final)
            {
                self.items.remove(pos);
            }
            self.echo_suppressed_count += 1;
            tracing::info!("Suppressed duplicated mic echo matching system audio");
            return None;
        }

        if let Some(pos) = self
            .items
            .iter()
            .rposition(|item| item.speaker == speaker && !item.is_final)
        {
            self.items[pos].text = trimmed.to_string();
            self.items[pos].is_final = true;
            self.items[pos].timestamp = now;
            let id = self.items[pos].id;
            Some((id, trimmed.to_string()))
        } else {
            let id = self.next_id;
            self.next_id = self.next_id.saturating_add(1);
            let them_label = (speaker == Speaker::Them).then_some(ThemSpeakerLabel::Pending);
            self.items.push_back(TranscriptItem {
                id,
                speaker,
                them_label,
                text: trimmed.to_string(),
                is_final: true,
                timestamp: now,
            });
            Some((id, trimmed.to_string()))
        }
    }

    /// Convenience helper for sample/demo insertions.
    pub fn push_final(&mut self, speaker: Speaker, text: String, is_final: bool) {
        let now = Instant::now();
        if is_final {
            let _ = self.apply_final(speaker, text, now);
        } else {
            self.apply_interim(speaker, text, now);
        }
    }

    /// Format the last 2 minutes of transcript as plain data lines (`Speaker 1: ...` / `Me: ...`).
    pub fn recent_two_minutes(&self, now: Instant) -> String {
        let window = Duration::from_secs(120);
        let mut lines = Vec::new();
        for item in &self.items {
            if now.saturating_duration_since(item.timestamp) <= window {
                let tag = match item.speaker {
                    Speaker::Me => "Me".to_string(),
                    Speaker::Them => match &item.them_label {
                        Some(ThemSpeakerLabel::Identified { speaker_id, .. }) => {
                            format!("Them ({})", self.speaker_display_name(*speaker_id))
                        }
                        Some(ThemSpeakerLabel::Unknown { .. }) => "Them (Unknown)".to_string(),
                        Some(ThemSpeakerLabel::Pending) | None => "Them".to_string(),
                    },
                };
                lines.push(format!("{tag}: {}", item.text));
            }
        }
        lines.join("\n")
    }

    /// Return the latest non-empty `"Them"` utterance (for manual "Answer now").
    pub fn latest_them_line(&self) -> Option<String> {
        self.items
            .iter()
            .rev()
            .find(|item| item.speaker == Speaker::Them && !item.text.trim().is_empty())
            .map(|item| item.text.clone())
    }

    /// Return the currently active un-finalized `"Them"` interim utterance, if any.
    pub fn active_them_interim(&self) -> Option<&TranscriptItem> {
        self.items
            .iter()
            .rev()
            .find(|item| item.speaker == Speaker::Them && !item.is_final)
    }
}

fn normalize_text(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Detect whether `me_norm` is a mic-picked-up duplicate of `them_norm` system audio.
pub fn texts_match_as_echo(me_norm: &str, them_norm: &str) -> bool {
    let me_words: Vec<&str> = me_norm.split_whitespace().collect();
    let them_words: Vec<&str> = them_norm.split_whitespace().collect();
    if me_words.len() < 3 || them_words.is_empty() {
        return false;
    }

    if them_norm.contains(me_norm) && me_norm.len() >= 12 {
        return true;
    }
    if me_norm.contains(them_norm) && them_words.len() >= 3 {
        let ratio = them_words.len() as f32 / me_words.len() as f32;
        if ratio >= 0.70 {
            return true;
        }
    }

    let mut counts: HashMap<&str, usize> = HashMap::new();
    for &w in &them_words {
        *counts.entry(w).or_insert(0) += 1;
    }
    let mut matched = 0usize;
    for &w in &me_words {
        if let Some(c) = counts.get_mut(w)
            && *c > 0
        {
            *c -= 1;
            matched += 1;
        }
    }
    let overlap = matched as f32 / me_words.len() as f32;
    overlap >= 0.75
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interim_updates_in_place_and_is_replaced_by_final() {
        let mut store = TranscriptStore::new();
        let t0 = Instant::now();

        store.apply_interim(Speaker::Them, "Can you".to_string(), t0);
        store.apply_interim(
            Speaker::Them,
            "Can you explain".to_string(),
            t0 + Duration::from_millis(100),
        );
        assert_eq!(store.items().len(), 1);
        assert!(!store.items()[0].is_final);
        assert_eq!(store.items()[0].text, "Can you explain");

        let committed = store.apply_final(
            Speaker::Them,
            "Can you explain the architecture?".to_string(),
            t0 + Duration::from_millis(300),
        );
        assert_eq!(
            committed.as_ref().map(|(_, s)| s.as_str()),
            Some("Can you explain the architecture?")
        );
        assert_eq!(store.items().len(), 1);
        assert!(store.items()[0].is_final);
        assert_eq!(store.items()[0].text, "Can you explain the architecture?");
    }

    #[test]
    fn them_and_me_interims_stay_independent() {
        let mut store = TranscriptStore::new();
        let t0 = Instant::now();

        store.apply_interim(Speaker::Them, "What is the".to_string(), t0);
        store.apply_interim(
            Speaker::Me,
            "Sure, let me walk through it".to_string(),
            t0 + Duration::from_millis(50),
        );
        assert_eq!(store.items().len(), 2);

        store.apply_final(
            Speaker::Them,
            "What is the timeline?".to_string(),
            t0 + Duration::from_millis(200),
        );
        assert_eq!(store.items().len(), 2);
        assert!(store.items()[0].is_final);
        assert!(!store.items()[1].is_final);
    }

    #[test]
    fn entries_older_than_five_minutes_are_pruned() {
        let mut store = TranscriptStore::new();
        let t0 = Instant::now();
        store.apply_final(Speaker::Them, "Old line".to_string(), t0);
        store.apply_final(
            Speaker::Me,
            "Recent distinct answer".to_string(),
            t0 + Duration::from_secs(301),
        );
        assert_eq!(store.items().len(), 1);
        assert_eq!(store.items()[0].text, "Recent distinct answer");
    }

    #[test]
    fn removes_duplicated_mic_text_when_speaker_bleeds_into_mic() {
        let mut store = TranscriptStore::new();
        let t0 = Instant::now();

        // Case 1: Them arrives first, Me echoes it 400 ms later.
        store.apply_final(
            Speaker::Them,
            "Can you walk us through your distributed caching design?".to_string(),
            t0,
        );
        let echo_res = store.apply_final(
            Speaker::Me,
            "Can you walk us through your distributed caching design".to_string(),
            t0 + Duration::from_millis(400),
        );
        assert!(echo_res.is_none());
        assert_eq!(store.items().len(), 1);
        assert_eq!(store.echo_suppressed_count, 1);

        // Case 2: Me arrives first, Them finalizes 300 ms later -> retroactive removal!
        let t1 = t0 + Duration::from_secs(5);
        store.apply_final(
            Speaker::Me,
            "What metrics improved after moving to Rust".to_string(),
            t1,
        );
        assert_eq!(store.items().len(), 2);
        store.apply_final(
            Speaker::Them,
            "What metrics improved after moving to Rust?".to_string(),
            t1 + Duration::from_millis(300),
        );
        assert_eq!(store.items().len(), 2);
        assert!(store.items().iter().all(|i| i.speaker == Speaker::Them));
        assert_eq!(store.echo_suppressed_count, 2);
    }

    #[test]
    fn renaming_speaker_updates_all_earlier_lines() {
        let mut store = TranscriptStore::new();
        let t0 = Instant::now();
        let (id1, _) = store
            .apply_final(Speaker::Them, "First question here?".to_string(), t0)
            .unwrap();
        let (id2, _) = store
            .apply_final(
                Speaker::Them,
                "Second question here?".to_string(),
                t0 + Duration::from_secs(2),
            )
            .unwrap();

        store.apply_speaker_label(
            id1,
            ThemSpeakerLabel::Identified {
                speaker_id: 1,
                confidence: 0.82,
            },
        );
        store.apply_speaker_label(
            id2,
            ThemSpeakerLabel::Identified {
                speaker_id: 1,
                confidence: 0.79,
            },
        );
        assert_eq!(store.format_them_badge(&store.items()[0]), "Speaker 1");

        store.rename_speaker(1, "Alice");
        assert_eq!(store.format_them_badge(&store.items()[0]), "Alice");
        assert_eq!(store.format_them_badge(&store.items()[1]), "Alice");
    }
}
