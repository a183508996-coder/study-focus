use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT};

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tone {
    #[default]
    Bell,
    Wood,
    Rise,
    Water,
}

impl Tone {
    pub const ALL: [Self; 4] = [Self::Bell, Self::Wood, Self::Rise, Self::Water];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bell => "清铃",
            Self::Wood => "木琴",
            Self::Rise => "上课铃",
            Self::Water => "水滴",
        }
    }

    pub fn play(self, volume: u8) {
        if volume == 0 {
            return;
        }
        std::thread::spawn(move || {
            let wave = self.wave(volume);
            // Synchronous playback on this worker keeps the buffer alive until playback ends.
            unsafe {
                PlaySoundW(
                    wave.as_ptr().cast(),
                    std::ptr::null_mut(),
                    SND_MEMORY | SND_NODEFAULT,
                );
            }
        });
    }

    fn wave(self, volume: u8) -> Vec<u8> {
        const RATE: u32 = 24000;
        let (notes, decay, harmonic): (&[f32], f32, f32) = match self {
            Self::Bell => (&[784.], 4., 2.01),
            Self::Wood => (&[523.25, 392.], 14., 3.9),
            Self::Rise => (&[523.25, 659.25, 784., 1046.5], 6., 2.),
            Self::Water => (&[660., 880.], 11., 2.),
        };
        let len = RATE * (800 + 200 * (notes.len() as u32 - 1)) / 1000;
        let mut data = b"RIFF".to_vec();
        data.extend((36 + len * 2).to_le_bytes());
        data.extend(b"WAVEfmt ");
        data.extend(16u32.to_le_bytes());
        data.extend([1, 0, 1, 0]);
        data.extend(RATE.to_le_bytes());
        data.extend((RATE * 2).to_le_bytes());
        data.extend([2, 0, 16, 0]);
        data.extend(b"data");
        data.extend((len * 2).to_le_bytes());
        for i in 0..len {
            let mut sample = 0.;
            for (j, freq) in notes.iter().enumerate() {
                let t = i as f32 / RATE as f32 - j as f32 * 0.2;
                if t < 0. {
                    break;
                }
                let time = if self == Self::Water {
                    t - 0.018 * (1. - (-30. * t).exp())
                } else {
                    t
                };
                let phase = TAU * freq * time;
                let envelope = (t * 150.).min(1.) * (-decay * t).exp();
                sample += envelope * (phase.sin() + 0.24 * (harmonic * phase).sin());
            }
            let fade = ((len - i - 1) as f32 / 480.).min(1.);
            data.extend(((sample * fade * 170. * volume.min(100) as f32) as i16).to_le_bytes());
        }
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reminders_are_distinct_with_local_gain_and_mute() {
        let mut sounds = std::collections::HashSet::new();
        for tone in Tone::ALL {
            let loud = tone.wave(100);
            assert_eq!(&loud[..4], b"RIFF");
            assert_eq!(
                u32::from_le_bytes(loud[40..44].try_into().unwrap()) as usize,
                loud.len() - 44
            );
            let peak = |wave: &[u8]| {
                wave[44..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs())
                    .max()
                    .unwrap()
            };
            assert_eq!(peak(&tone.wave(0)), 0);
            assert!((10000..32000).contains(&peak(&loud)));
            assert!(peak(&loud).abs_diff(2 * peak(&tone.wave(50))) <= 1);
            assert!(sounds.insert(loud));
        }
    }
}
