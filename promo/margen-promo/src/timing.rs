pub const FPS: usize = 30;
pub const BEAT_FRAMES: usize = 15;
pub const SECTION_BEATS: [usize; 11] = [4, 8, 4, 4, 4, 4, 8, 4, 4, 8, 8];
pub const TOTAL_BEATS: usize = {
    let mut total = 0;
    let mut i = 0;
    while i < SECTION_BEATS.len() {
        total += SECTION_BEATS[i];
        i += 1;
    }
    total
};
pub const BEAT: f32 = BEAT_FRAMES as f32 / FPS as f32;

const SOURCE_BPM: f32 = 128.0;
// Measured downbeat at 1:33.750. At this rate the track's final kick drops out at 28s.
pub const MUSIC_IN: f32 = 93.75;
pub const MUSIC_RATE: f32 = 60.0 / (BEAT * SOURCE_BPM);
